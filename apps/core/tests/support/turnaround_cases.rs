//! Shared proofs for turnaround (roadmap Phase 6, `.kiro/specs/inventory-orders/`),
//! slice S10: reorder rules, reorder suggestions, stock turns, stock aging and
//! the order and purchase cycles. A child module of `inventory_orders_cases.rs`,
//! so it is included by both `tests/inventory_orders_db.rs` (any Postgres,
//! proptest drives the generated scenarios) and
//! `tests-container/tests/inventory_orders.rs` (Docker suite, which walks the
//! same scenario space exhaustively). It reuses that file's tenant, world and
//! plumbing and reads through the same functions the v2 reads call.

use super::*;

use chrono::NaiveDate;
use core_lib::finance::inventory::turnaround_data as data;
use core_lib::finance::inventory::types::{IssueSpec, ReplenishmentRule, ReplenishmentSetSpec};

/// The migration under test, byte for byte.
const M4_SQL: &str = include_str!(
    "../../migrations/tenant_template/src/m20261120_000403_inventory_replenishment.sql"
);

fn d(s: &str) -> Decimal {
    s.parse().unwrap()
}

fn date(s: &str) -> NaiveDate {
    s.parse().unwrap()
}

fn account_date(s: &str) -> AccountingDate {
    AccountingDate::parse(s).unwrap()
}

// ---------------------------------------------------------------------------
// plumbing: reads and commands
// ---------------------------------------------------------------------------

async fn reorder(
    reg: &DbRegistry,
    t: &Tenant,
    warehouse: Option<Uuid>,
    item: Option<Uuid>,
) -> data::ReorderReport {
    let tx = begin(reg, t).await;
    let report = data::reorder_report(&tx, &t.ctx.entity_id(), warehouse.as_ref(), item.as_ref())
        .await
        .expect("reorder report");
    tx.rollback().await.ok();
    report
}

async fn turnaround_for(
    reg: &DbRegistry,
    t: &Tenant,
    from: &str,
    to: &str,
    item: Option<Uuid>,
    warehouse: Option<Uuid>,
) -> Result<data::TurnaroundFigures, InventoryError> {
    let tx = begin(reg, t).await;
    let out = data::turnaround(
        &tx,
        &t.ctx.entity_id(),
        date(from),
        date(to),
        item.as_ref(),
        warehouse.as_ref(),
    )
    .await;
    tx.rollback().await.ok();
    out
}

async fn aging_for(
    reg: &DbRegistry,
    t: &Tenant,
    today: &str,
    item: Option<Uuid>,
    warehouse: Option<Uuid>,
) -> data::AgingReport {
    let tx = begin(reg, t).await;
    let out = data::stock_aging(
        &tx,
        &t.ctx.entity_id(),
        date(today),
        item.as_ref(),
        warehouse.as_ref(),
    )
    .await
    .expect("stock aging");
    tx.rollback().await.ok();
    out
}

async fn order_cycle_for(
    reg: &DbRegistry,
    t: &Tenant,
    from: &str,
    to: &str,
    item: Option<Uuid>,
    warehouse: Option<Uuid>,
) -> data::CycleReport {
    let tx = begin(reg, t).await;
    let out = data::order_cycle(
        &tx,
        &t.ctx.entity_id(),
        date(from),
        date(to),
        item.as_ref(),
        warehouse.as_ref(),
    )
    .await
    .expect("order cycle");
    tx.rollback().await.ok();
    out
}

async fn po_cycle_for(
    reg: &DbRegistry,
    t: &Tenant,
    from: &str,
    to: &str,
    item: Option<Uuid>,
    warehouse: Option<Uuid>,
) -> data::CycleReport {
    let tx = begin(reg, t).await;
    let out = data::po_cycle(
        &tx,
        &t.ctx.entity_id(),
        date(from),
        date(to),
        item.as_ref(),
        warehouse.as_ref(),
    )
    .await
    .expect("purchase cycle");
    tx.rollback().await.ok();
    out
}

fn rule(point: &str, qty: &str, lead: i32, vendor: Option<Uuid>) -> ReplenishmentRule {
    ReplenishmentRule {
        reorder_point: d(point),
        reorder_qty: d(qty),
        lead_time_days: lead,
        preferred_vendor_party_id: vendor,
    }
}

async fn set_rule(
    reg: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    key: &str,
    item: Uuid,
    warehouse: Uuid,
    expected_version: i64,
    rule: Option<ReplenishmentRule>,
) -> Result<Execution, InventoryError> {
    service::set_replenishment(
        reg,
        ctx,
        key,
        ReplenishmentSetSpec {
            item_id: item,
            warehouse_id: warehouse,
            expected_version,
            rule,
        },
    )
    .await
}

async fn rule_snapshot(reg: &DbRegistry, t: &Tenant) -> String {
    scalar(
        reg,
        t,
        "SELECT COALESCE(string_agg(entity_id::text || ':' || item_id::text || ':' \
         || warehouse_id::text || ':' || reorder_point::text || ':' || reorder_qty::text \
         || ':' || lead_time_days::text || ':' || COALESCE(preferred_vendor_party_id::text, '-') \
         || ':' || row_version::text, ',' ORDER BY entity_id, item_id, warehouse_id), '') \
         FROM inv_replenishment_rules",
    )
    .await
}

// ---------------------------------------------------------------------------
// fixtures: a fresh stock item with its catalog item, two warehouses, vendors
// ---------------------------------------------------------------------------

/// One stock item (each, or the BOX of twelve) with its catalog item, two
/// warehouses, a preferred vendor, another vendor, and a customer.
pub struct Fresh {
    pub item: Uuid,
    pub catalog: Uuid,
    pub here: Uuid,
    pub there: Uuid,
    pub vendor: Uuid,
    pub other_vendor: Uuid,
    pub customer: Uuid,
}

async fn fresh(reg: &DbRegistry, t: &Tenant, w: &World) -> Fresh {
    let n = w.next();
    let item: Uuid = committed(
        &service::create_item(
            reg,
            &t.ctx,
            &format!("ta-item-{n}"),
            ItemCreateSpec {
                sku: format!("TA-{n}"),
                name: format!("Turnaround item {n}"),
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
        "item",
    )["item_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let here = new_warehouse(reg, t, w, "ta").await;
    let there = new_warehouse(reg, t, w, "ta").await;
    let id = Uuid::new_v4;
    let (catalog, vendor, other_vendor, customer, cmd) = (id(), id(), id(), id(), id());
    exec(
        reg,
        t,
        &format!(
            "INSERT INTO parties (party_id, entity_id, display_name, party_kind, status, \
               created_command_id, created_by_kind, created_by_id) VALUES \
             ('{vendor}', '{e}', 'Preferred vendor {n}', 'ORGANIZATION', 'ACTIVE', '{cmd}', 'USER', '{cmd}'), \
             ('{other_vendor}', '{e}', 'Other vendor {n}', 'ORGANIZATION', 'ACTIVE', '{cmd}', 'USER', '{cmd}'), \
             ('{customer}', '{e}', 'Customer {n}', 'ORGANIZATION', 'ACTIVE', '{cmd}', 'USER', '{cmd}'); \
             INSERT INTO party_roles (party_role_id, entity_id, party_id, role, opened_command_id) VALUES \
             ('{}', '{e}', '{vendor}', 'VENDOR', '{cmd}'), \
             ('{}', '{e}', '{other_vendor}', 'VENDOR', '{cmd}'), \
             ('{}', '{e}', '{customer}', 'CUSTOMER', '{cmd}'); \
             INSERT INTO catalog_items (catalog_item_id, entity_id, sku, label, status, inv_item_id) \
             VALUES ('{catalog}', '{e}', 'CTA-{n}', 'Turnaround item {n}', 'ACTIVE', '{item}')",
            id(),
            id(),
            id(),
            e = w.entity,
        ),
    )
    .await;
    Fresh {
        item,
        catalog,
        here,
        there,
        vendor,
        other_vendor,
        customer,
    }
}

/// A stock item of ANOTHER entity of the same tenant, with a warehouse, a
/// balance and a vendor party, to prove nothing of it is ever read or written.
struct Foreign {
    item: Uuid,
    vendor: Uuid,
    location: Uuid,
}

async fn foreign(reg: &DbRegistry, t: &Tenant, w: &World) -> Foreign {
    let id = Uuid::new_v4;
    let (item, vendor, cmd) = (id(), id(), id());
    let n = w.next();
    let location: Uuid = scalar(
        reg,
        t,
        &format!(
            "SELECT location_id FROM inv_locations WHERE warehouse_id = '{}'",
            w.foreign_warehouse
        ),
    )
    .await
    .parse()
    .unwrap();
    exec(
        reg,
        t,
        &format!(
            // A tenant schema holds one entity profile, so the other entity's rows
            // are inserted with foreign keys and triggers off: they stand for a
            // second entity whose profile lives elsewhere.
            "SET LOCAL session_replication_role = replica; \
             INSERT INTO inv_items (item_id, entity_id, sku, name, base_uom, stock_policy, \
               inventory_account_id, cogs_account_id, adjustment_account_id, created_command_id) \
             VALUES ('{item}', '{fe}', 'FOREIGN-{n}', 'Foreign item', 'EA', 'NON_NEGATIVE', \
               '{a1}', '{a2}', '{a3}', '{cmd}'); \
             INSERT INTO parties (party_id, entity_id, display_name, party_kind, status, \
               created_command_id, created_by_kind, created_by_id) \
             VALUES ('{vendor}', '{fe}', 'Foreign vendor {n}', 'ORGANIZATION', 'ACTIVE', '{cmd}', 'USER', '{cmd}'); \
             INSERT INTO party_roles (party_role_id, entity_id, party_id, role, opened_command_id) \
             VALUES ('{}', '{fe}', '{vendor}', 'VENDOR', '{cmd}'); \
             INSERT INTO inv_stock_balances (entity_id, item_id, warehouse_id, location_id, \
               qty_physical, value, unit_cost) \
             VALUES ('{fe}', '{item}', '{fw}', '{location}', 7, 70, 10)",
            id(),
            fe = w.foreign_entity,
            fw = w.foreign_warehouse,
            a1 = w.accts["1300"],
            a2 = w.accts["5100"],
            a3 = w.accts["5999"],
        ),
    )
    .await;
    Foreign {
        item,
        vendor,
        location,
    }
}

// ---------------------------------------------------------------------------
// the command: inventory.replenishment.set
// ---------------------------------------------------------------------------

/// Requirement 6.1: a person with `entity:manage` sets, per item and warehouse, a
/// reorder point (>= 0), a reorder quantity (> 0), a lead time (0 to 365 whole
/// days) and an optional VENDOR as the preferred vendor, and clears the rule
/// again. The rule moves under `expected_version`, a replay returns the original
/// receipt, and every refusal leaves the rules untouched.
pub async fn s10_replenishment_set_validates_versions_and_replays(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
) {
    let f = fresh(reg, t, w).await;
    let n = w.next();
    let key = |label: &str| format!("s10-{n}-{label}");
    let before = rule_snapshot(reg, t).await;

    // Every refusal names its reason and writes nothing.
    let cases: Vec<(&str, Option<ReplenishmentRule>, i64, &str, &str)> = vec![
        (
            "point-negative",
            Some(rule("-1", "6", 7, None)),
            0,
            "FORBIDDEN",
            "reorder_point_invalid",
        ),
        (
            "point-places",
            Some(rule("1.123456789", "6", 7, None)),
            0,
            "FORBIDDEN",
            "reorder_point_invalid",
        ),
        (
            "point-huge",
            Some(rule("100000000000000000000", "6", 7, None)),
            0,
            "FORBIDDEN",
            "reorder_point_invalid",
        ),
        (
            "qty-zero",
            Some(rule("5", "0", 7, None)),
            0,
            "FORBIDDEN",
            "reorder_qty_invalid",
        ),
        (
            "qty-places",
            Some(rule("5", "0.000000001", 7, None)),
            0,
            "FORBIDDEN",
            "reorder_qty_invalid",
        ),
        (
            "lead-high",
            Some(rule("5", "6", 366, None)),
            0,
            "FORBIDDEN",
            "lead_time_invalid",
        ),
        (
            "lead-low",
            Some(rule("5", "6", -1, None)),
            0,
            "FORBIDDEN",
            "lead_time_invalid",
        ),
        (
            "version-negative",
            Some(rule("5", "6", 7, None)),
            -1,
            "FORBIDDEN",
            "expected_version_invalid",
        ),
        (
            "version-ahead",
            Some(rule("5", "6", 7, None)),
            4,
            "VERSION_CONFLICT",
            "inv_replenishment_rules:",
        ),
        (
            "not-a-vendor",
            Some(rule("5", "6", 7, Some(f.customer))),
            0,
            "FORBIDDEN",
            "party_not_vendor",
        ),
    ];
    for (label, rule, version, code, reason) in cases {
        let r = set_rule(reg, &t.ctx, &key(label), f.item, f.here, version, rule).await;
        let (c, why) = refusal(&r, label);
        assert_eq!(c, code, "{label}");
        assert!(why.starts_with(reason), "{label}: {why}");
        assert_eq!(rule_snapshot(reg, t).await, before, "{label} wrote a rule");
    }

    // An inactive vendor, an unknown party and another entity's party.
    let sleeper = Uuid::new_v4();
    let cmd = Uuid::new_v4();
    exec(
        reg,
        t,
        &format!(
            "INSERT INTO parties (party_id, entity_id, display_name, party_kind, status, \
               created_command_id, created_by_kind, created_by_id) \
             VALUES ('{sleeper}', '{}', 'Dormant vendor', 'ORGANIZATION', 'INACTIVE', '{cmd}', 'USER', '{cmd}'); \
             INSERT INTO party_roles (party_role_id, entity_id, party_id, role, opened_command_id) \
             VALUES ('{}', '{}', '{sleeper}', 'VENDOR', '{cmd}')",
            w.entity,
            Uuid::new_v4(),
            w.entity
        ),
    )
    .await;
    let r = set_rule(
        reg,
        &t.ctx,
        &key("inactive-vendor"),
        f.item,
        f.here,
        0,
        Some(rule("5", "6", 7, Some(sleeper))),
    )
    .await;
    assert_eq!(
        refusal(&r, "inactive vendor"),
        ("FORBIDDEN".into(), "party_inactive".into())
    );

    // A warehouse that is no longer active takes no new rule.
    let retired = new_warehouse(reg, t, w, "ta").await;
    committed(
        &service::deactivate_warehouse(
            reg,
            &t.ctx,
            &key("retire"),
            WarehouseDeactivateSpec {
                warehouse_id: retired,
            },
        )
        .await,
        "deactivate",
    );
    let r = set_rule(
        reg,
        &t.ctx,
        &key("retired"),
        f.item,
        retired,
        0,
        Some(rule("5", "6", 7, None)),
    )
    .await;
    let (code, reason) = refusal(&r, "inactive warehouse");
    assert_eq!(code, "FORBIDDEN");
    assert!(reason.starts_with("warehouse_inactive:"), "{reason}");
    assert_eq!(rule_snapshot(reg, t).await, before);

    // A person without entity:manage cannot set a rule.
    let r = set_rule(
        reg,
        &t.clerk,
        &key("clerk"),
        f.item,
        f.here,
        0,
        Some(rule("5", "6", 7, None)),
    )
    .await;
    assert_eq!(
        refusal(&r, "clerk"),
        ("FORBIDDEN".into(), "capability:entity:manage".into())
    );

    // Create: version 1, no previous values.
    let created = set_rule(
        reg,
        &t.ctx,
        &key("create"),
        f.item,
        f.here,
        0,
        Some(rule("10", "6.50", 7, Some(f.vendor))),
    )
    .await;
    let made = committed(&created, "create");
    assert_eq!(made["cleared"], false);
    assert_eq!(made["previous"], Json::Null);
    assert_eq!(made["rule"]["reorder_point"], "10");
    assert_eq!(made["rule"]["reorder_qty"], "6.5");
    assert_eq!(made["rule"]["lead_time_days"], 7);
    assert_eq!(
        made["rule"]["preferred_vendor_party_id"],
        f.vendor.to_string()
    );
    assert_eq!(made["rule"]["row_version"], 1);

    // A replay of the same key returns the same receipt and adds nothing.
    let replay = set_rule(
        reg,
        &t.ctx,
        &key("create"),
        f.item,
        f.here,
        0,
        Some(rule("10", "6.50", 7, Some(f.vendor))),
    )
    .await;
    assert!(is_replay(&replay));
    assert_eq!(committed(&replay, "replay"), made);
    // The same key with other values is a conflict, never a second rule.
    let clash = set_rule(
        reg,
        &t.ctx,
        &key("create"),
        f.item,
        f.here,
        0,
        Some(rule("99", "6.50", 7, Some(f.vendor))),
    )
    .await;
    assert_eq!(refusal(&clash, "reused key").0, "IDEMPOTENCY_CONFLICT");

    // A second create (expected 0) now loses.
    let r = set_rule(
        reg,
        &t.ctx,
        &key("create-again"),
        f.item,
        f.here,
        0,
        Some(rule("11", "6", 7, None)),
    )
    .await;
    assert_eq!(refusal(&r, "second create").0, "VERSION_CONFLICT");

    // Update at the version read: version 2, the old values are in the receipt.
    let updated = committed(
        &set_rule(
            reg,
            &t.ctx,
            &key("update"),
            f.item,
            f.here,
            1,
            Some(rule("0", "0.00000001", 365, None)),
        )
        .await,
        "update",
    );
    assert_eq!(updated["rule"]["row_version"], 2);
    assert_eq!(updated["rule"]["reorder_point"], "0");
    assert_eq!(updated["rule"]["reorder_qty"], "0.00000001");
    assert_eq!(updated["rule"]["lead_time_days"], 365);
    assert_eq!(updated["rule"]["preferred_vendor_party_id"], Json::Null);
    assert_eq!(updated["previous"]["reorder_point"], "10");
    assert_eq!(updated["previous"]["reorder_qty"], "6.5");
    assert_eq!(
        updated["previous"]["preferred_vendor_party_id"],
        f.vendor.to_string()
    );
    // A stale update changes nothing.
    let stale = set_rule(
        reg,
        &t.ctx,
        &key("stale"),
        f.item,
        f.here,
        1,
        Some(rule("50", "6", 7, None)),
    )
    .await;
    assert_eq!(refusal(&stale, "stale update").0, "VERSION_CONFLICT");
    assert_eq!(
        scalar(
            reg,
            t,
            &format!(
                "SELECT reorder_point::text || ':' || row_version::text FROM inv_replenishment_rules \
                 WHERE item_id = '{}' AND warehouse_id = '{}'",
                f.item, f.here
            )
        )
        .await,
        "0.00000000:2"
    );

    // Clear: stale version first, then the version read.
    let stale_clear = set_rule(reg, &t.ctx, &key("clear-stale"), f.item, f.here, 1, None).await;
    assert_eq!(refusal(&stale_clear, "stale clear").0, "VERSION_CONFLICT");
    let cleared = committed(
        &set_rule(reg, &t.ctx, &key("clear"), f.item, f.here, 2, None).await,
        "clear",
    );
    assert_eq!(cleared["cleared"], true);
    assert_eq!(cleared["rule"], Json::Null);
    assert_eq!(cleared["previous"]["lead_time_days"], 365);
    assert_eq!(rule_snapshot(reg, t).await, before);
    // Clearing a rule that is not there is not found.
    let gone = set_rule(reg, &t.ctx, &key("clear-gone"), f.item, f.here, 0, None).await;
    assert_eq!(refusal(&gone, "clear nothing").0, "RESOURCE_NOT_FOUND");

    // The table guards the version and the identity.
    let rule_id = format!("item_id = '{}' AND warehouse_id = '{}'", f.item, f.here);
    committed(
        &set_rule(
            reg,
            &t.ctx,
            &key("guard"),
            f.item,
            f.here,
            0,
            Some(rule("3", "4", 5, None)),
        )
        .await,
        "recreate",
    );
    for (what, sql) in [
        (
            "a version that jumps",
            format!("UPDATE inv_replenishment_rules SET row_version = row_version + 2 WHERE {rule_id}"),
        ),
        (
            "a version that stands still",
            format!("UPDATE inv_replenishment_rules SET reorder_qty = 9 WHERE {rule_id}"),
        ),
        (
            "a moved item",
            format!(
                "UPDATE inv_replenishment_rules SET item_id = '{}', row_version = row_version + 1 \
                 WHERE {rule_id}",
                Uuid::new_v4()
            ),
        ),
        (
            "a zero reorder quantity",
            format!(
                "UPDATE inv_replenishment_rules SET reorder_qty = 0, row_version = row_version + 1 \
                 WHERE {rule_id}"
            ),
        ),
        (
            "a lead time of a year and a day",
            format!(
                "UPDATE inv_replenishment_rules SET lead_time_days = 366, row_version = row_version + 1 \
                 WHERE {rule_id}"
            ),
        ),
    ] {
        assert!(exec_fails(reg, t, &sql).await, "the table accepted {what}");
    }
    exec(
        reg,
        t,
        &format!("DELETE FROM inv_replenishment_rules WHERE {rule_id}"),
    )
    .await;
    assert_eq!(rule_snapshot(reg, t).await, before);

    // A rule at a warehouse or for an item that is no longer active asks for no
    // reorder: neither can take stock, so it would stay due for ever.
    let parked = new_warehouse(reg, t, w, "ta").await;
    committed(
        &set_rule(
            reg,
            &t.ctx,
            &key("parked"),
            f.item,
            parked,
            0,
            Some(rule("5", "6", 7, None)),
        )
        .await,
        "rule at a warehouse about to retire",
    );
    let listed = |report: &data::ReorderReport, warehouse: Uuid| {
        report
            .lines
            .iter()
            .any(|l| l.warehouse_id == warehouse && l.item_id == f.item)
    };
    assert!(listed(&reorder(reg, t, None, Some(f.item)).await, parked));
    committed(
        &service::deactivate_warehouse(
            reg,
            &t.ctx,
            &key("park"),
            WarehouseDeactivateSpec {
                warehouse_id: parked,
            },
        )
        .await,
        "retire the warehouse",
    );
    assert!(!listed(&reorder(reg, t, None, Some(f.item)).await, parked));
    // The rule is still there and can be cleared by its version.
    assert_eq!(
        scalar(
            reg,
            t,
            &format!(
                "SELECT count(*) FROM inv_replenishment_rules WHERE warehouse_id = '{parked}'"
            )
        )
        .await,
        "1"
    );
    committed(
        &set_rule(reg, &t.ctx, &key("unpark"), f.item, parked, 1, None).await,
        "clear the rule of the retired warehouse",
    );

    // Two first creates at once: one wins, the other is told the rule moved.
    let (key_a, key_b) = (key("race-a"), key("race-b"));
    let (a, b) = tokio::join!(
        set_rule(
            reg,
            &t.ctx,
            &key_a,
            f.item,
            f.there,
            0,
            Some(rule("1", "2", 3, None)),
        ),
        set_rule(
            reg,
            &t.ctx,
            &key_b,
            f.item,
            f.there,
            0,
            Some(rule("4", "5", 6, None)),
        )
    );
    let outcomes = [
        receipt_of(&a).0 == "SUCCEEDED",
        receipt_of(&b).0 == "SUCCEEDED",
    ];
    assert_eq!(
        outcomes.iter().filter(|ok| **ok).count(),
        1,
        "exactly one create wins: {a:?} {b:?}"
    );
    let loser = if outcomes[0] { &b } else { &a };
    assert_eq!(refusal(loser, "racing create").0, "VERSION_CONFLICT");
    assert_eq!(
        scalar(
            reg,
            t,
            &format!(
                "SELECT count(*) FROM inv_replenishment_rules WHERE item_id = '{}' \
                 AND warehouse_id = '{}'",
                f.item, f.there
            )
        )
        .await,
        "1"
    );
}

/// Property 25, replenishment part: `inventory.replenishment.set` given an item,
/// a warehouse or a vendor from another entity of the same tenant is refused
/// `RESOURCE_NOT_FOUND` exactly as for a random id, and writes nothing.
///
/// Validates: Requirement 10.4.
pub async fn p25_replenishment_case(reg: &DbRegistry, t: &Tenant, w: &World, random: Uuid) {
    let f = fresh(reg, t, w).await;
    let other = foreign(reg, t, w).await;
    let n = w.next();
    let before = rule_snapshot(reg, t).await;
    let ask = |label: &str, item: Uuid, warehouse: Uuid, vendor: Option<Uuid>| {
        let key = format!("p25r-{n}-{label}");
        let rule = Some(rule("5", "6", 7, vendor));
        async move { set_rule(reg, &t.ctx, &key, item, warehouse, 0, rule).await }
    };
    // (the id that is tried, the id it stands in for, where it sits in the request)
    let tries = [
        ("item", other.item, random),
        ("warehouse", w.foreign_warehouse, random),
        ("vendor", other.vendor, random),
    ];
    for (what, foreign_id, random_id) in tries {
        let (foreign_result, random_result) = match what {
            "item" => (
                ask("f-item", foreign_id, f.here, None).await,
                ask("r-item", random_id, f.here, None).await,
            ),
            "warehouse" => (
                ask("f-wh", f.item, foreign_id, None).await,
                ask("r-wh", f.item, random_id, None).await,
            ),
            _ => (
                ask("f-vendor", f.item, f.here, Some(foreign_id)).await,
                ask("r-vendor", f.item, f.here, Some(random_id)).await,
            ),
        };
        let (fc, fr) = refusal(&foreign_result, "foreign id");
        let (rc, rr) = refusal(&random_result, "random id");
        assert_eq!(fc, "RESOURCE_NOT_FOUND", "foreign {what}");
        assert_eq!(rc, fc, "the same refusal code for {what}");
        assert_eq!(
            fr.replace(&foreign_id.to_string(), "ID"),
            rr.replace(&random_id.to_string(), "ID"),
            "the same refusal wording for {what}, so no existence oracle across entities"
        );
        assert_eq!(
            rule_snapshot(reg, t).await,
            before,
            "{what}: nothing written"
        );
    }
    // Clearing with another entity's ids finds no rule, as for a random id.
    for (label, item, warehouse) in [
        ("clear-item", other.item, f.here),
        ("clear-wh", f.item, w.foreign_warehouse),
    ] {
        let r = set_rule(
            reg,
            &t.ctx,
            &format!("p25r-{n}-{label}"),
            item,
            warehouse,
            0,
            None,
        )
        .await;
        assert_eq!(refusal(&r, label).0, "RESOURCE_NOT_FOUND");
    }
    // A rule of another entity is never read, though it sits in the same tenant.
    exec(
        reg,
        t,
        &format!(
            "INSERT INTO inv_replenishment_rules (entity_id, item_id, warehouse_id, reorder_point, \
               reorder_qty, lead_time_days, created_command_id, updated_command_id) \
             VALUES ('{}', '{}', '{}', 50, 5, 3, '{}', '{}')",
            w.foreign_entity,
            other.item,
            w.foreign_warehouse,
            Uuid::new_v4(),
            Uuid::new_v4()
        ),
    )
    .await;
    let seen = reorder(reg, t, None, None).await;
    assert!(
        seen.lines.iter().all(|l| l.item_id != other.item)
            && seen.exceptions.iter().all(|e| e.item_id != other.item),
        "another entity's rule must not be read"
    );
    exec(
        reg,
        t,
        &format!(
            "DELETE FROM inv_replenishment_rules WHERE entity_id = '{}'",
            w.foreign_entity
        ),
    )
    .await;
    assert_eq!(
        scalar(
            reg,
            t,
            &format!(
                "SELECT count(*) FROM inv_stock_balances WHERE item_id = '{}'",
                other.item
            )
        )
        .await,
        "1",
        "the other entity's stock is untouched ({})",
        other.location
    );
}

// ---------------------------------------------------------------------------
// Property 13: projected available and the price source (requirements 6.2, 6.4)
// ---------------------------------------------------------------------------

/// How a purchase order line is bought.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Each,
    /// The BOX of twelve, which the item converts.
    Box,
    /// A unit the item has no conversion for.
    Pallet,
}

impl Unit {
    pub fn from_index(i: u8) -> Unit {
        [Unit::Each, Unit::Box, Unit::Pallet][usize::from(i) % 3]
    }
    fn code(self) -> &'static str {
        match self {
            Unit::Each => "EA",
            Unit::Box => "box",
            Unit::Pallet => "PALLET",
        }
    }
    fn per_base(self) -> Option<i64> {
        match self {
            Unit::Each => Some(1),
            Unit::Box => Some(12),
            Unit::Pallet => None,
        }
    }
}

/// The lifecycles a purchase order can be in.
const PO_LIFECYCLES: [&str; 8] = [
    "DRAFT",
    "SUBMITTED",
    "APPROVED",
    "REJECTED",
    "PARTIALLY_RECEIVED",
    "RECEIVED",
    "CLOSED",
    "CANCELLED",
];
/// The ones that are still to arrive.
const OPEN_PO: [&str; 3] = ["SUBMITTED", "APPROVED", "PARTIALLY_RECEIVED"];
/// The ones a person approved, which may set a price.
const PRICED_PO: [&str; 4] = ["APPROVED", "PARTIALLY_RECEIVED", "RECEIVED", "CLOSED"];

/// One purchase order with one goods line for the item. Every order gets an
/// `APPROVED` event, whatever its lifecycle, so only the lifecycle (never the
/// event) can keep a draft or a cancelled order from setting the price.
#[derive(Clone, Debug)]
pub struct PoSpec {
    pub lifecycle: u8,
    pub unit: u8,
    pub ordered: u8,
    pub received: u8,
    pub returned: u8,
    pub cancelled: u8,
    /// Four places, so 12345 is 1.2345.
    pub price: u32,
    /// Days after the first approval.
    pub approved_day: u8,
    pub preferred_vendor: bool,
}

impl PoSpec {
    fn normalised(&self) -> PoSpec {
        let ordered = self.ordered.clamp(1, 30);
        let received = self.received.min(ordered);
        let returned = self.returned.min(received);
        // The table allows cancelling only what is outstanding.
        let cancelled = self.cancelled.min(ordered - received + returned);
        PoSpec {
            lifecycle: self.lifecycle % 8,
            unit: self.unit % 3,
            ordered,
            received,
            returned,
            cancelled,
            price: self.price.clamp(1, 200_000),
            approved_day: self.approved_day,
            preferred_vendor: self.preferred_vendor,
        }
    }

    fn outstanding(&self) -> i64 {
        (i64::from(self.ordered)
            - (i64::from(self.received) - i64::from(self.returned))
            - i64::from(self.cancelled))
        .max(0)
    }
}

/// How a sales order is placed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Where {
    Here,
    There,
    Nowhere,
}

impl Where {
    pub fn from_index(i: u8) -> Where {
        [Where::Here, Where::There, Where::Nowhere][usize::from(i) % 3]
    }
}

const SO_LIFECYCLES: [&str; 6] = [
    "DRAFT",
    "CONFIRMED",
    "PARTIALLY_DELIVERED",
    "DELIVERED",
    "CLOSED",
    "CANCELLED",
];

/// One sales order with one stock line for the item.
#[derive(Clone, Debug)]
pub struct SoSpec {
    pub lifecycle: u8,
    pub place: u8,
    pub boxed: bool,
    pub ordered: u8,
    pub delivered: u8,
    pub returned: u8,
    pub cancelled: u8,
    pub reserve: bool,
}

impl SoSpec {
    fn normalised(&self) -> SoSpec {
        let ordered = self.ordered.clamp(1, 20);
        let delivered = self.delivered.min(ordered);
        let returned = self.returned.min(delivered);
        // delivered - returned + cancelled <= ordered
        let cancelled = self.cancelled.min(ordered - delivered + returned);
        SoSpec {
            lifecycle: self.lifecycle % 6,
            place: self.place % 3,
            boxed: self.boxed,
            ordered,
            delivered,
            returned,
            cancelled,
            reserve: self.reserve,
        }
    }

    fn per(&self) -> i64 {
        if self.boxed {
            12
        } else {
            1
        }
    }

    fn is_open(&self) -> bool {
        matches!(
            SO_LIFECYCLES[usize::from(self.lifecycle)],
            "CONFIRMED" | "PARTIALLY_DELIVERED"
        )
    }

    /// Outstanding quantity in base units.
    fn outstanding_base(&self) -> i64 {
        (i64::from(self.ordered) - i64::from(self.delivered) + i64::from(self.returned)
            - i64::from(self.cancelled))
            * self.per()
    }
}

/// One generated stock position, set of orders and set of purchase orders.
#[derive(Clone, Debug)]
pub struct P13Scenario {
    pub physical: u8,
    pub reserved: u8,
    pub point: u8,
    pub qty: u8,
    pub pos: Vec<PoSpec>,
    pub orders: Vec<SoSpec>,
    pub preferred: bool,
    pub lead_time: u16,
}

impl P13Scenario {
    pub fn normalised(&self) -> P13Scenario {
        P13Scenario {
            physical: self.physical.min(60),
            reserved: self.reserved,
            point: self.point.min(80),
            qty: self.qty.clamp(1, 25),
            pos: self.pos.iter().take(5).map(PoSpec::normalised).collect(),
            orders: self.orders.iter().take(5).map(SoSpec::normalised).collect(),
            preferred: self.preferred,
            lead_time: self.lead_time % 366,
        }
    }

    /// A spread of scenarios for the suite that cannot generate: every purchase
    /// order lifecycle and unit, every sales order lifecycle and place, and
    /// pseudo-random mixes.
    pub fn all() -> Vec<P13Scenario> {
        let mut out = Vec::new();
        let po = |lifecycle: u8, unit: u8, preferred: bool, day: u8, price: u32| PoSpec {
            lifecycle,
            unit,
            ordered: 12,
            received: 3,
            returned: 1,
            cancelled: 2,
            price,
            approved_day: day,
            preferred_vendor: preferred,
        };
        let so = |lifecycle: u8, place: u8, boxed: bool, reserve: bool| SoSpec {
            lifecycle,
            place,
            boxed,
            ordered: 9,
            delivered: 4,
            returned: 1,
            cancelled: 1,
            reserve,
        };
        let base = P13Scenario {
            physical: 20,
            reserved: 3,
            point: 15,
            qty: 7,
            pos: vec![],
            orders: vec![],
            preferred: true,
            lead_time: 9,
        };
        for lifecycle in 0..8u8 {
            for unit in 0..3u8 {
                out.push(P13Scenario {
                    pos: vec![po(lifecycle, unit, true, 5, 12_000)],
                    ..base.clone()
                });
            }
        }
        for lifecycle in 0..6u8 {
            for place in 0..3u8 {
                for reserve in [false, true] {
                    out.push(P13Scenario {
                        orders: vec![so(lifecycle, place, place == 1, reserve)],
                        ..base.clone()
                    });
                }
            }
        }
        // The price comes from the newest approved order of the preferred
        // vendor, whatever newer orders there are.
        out.push(P13Scenario {
            pos: vec![
                po(2, 0, true, 1, 10_000),
                po(5, 0, true, 9, 20_000),
                po(0, 0, true, 20, 30_000),
                po(7, 0, true, 21, 40_000),
                po(1, 0, true, 22, 50_000),
            ],
            ..base.clone()
        });
        out.push(P13Scenario {
            pos: vec![po(6, 1, true, 4, 12_000), po(2, 0, false, 30, 99_000)],
            ..base.clone()
        });
        out.push(P13Scenario {
            preferred: false,
            pos: vec![po(2, 0, true, 4, 12_000)],
            ..base.clone()
        });
        // Pseudo-random mixes.
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for _ in 0..40 {
            let pos = (0..(next() % 5))
                .map(|_| PoSpec {
                    lifecycle: (next() % 8) as u8,
                    unit: (next() % 3) as u8,
                    ordered: (next() % 30) as u8,
                    received: (next() % 30) as u8,
                    returned: (next() % 10) as u8,
                    cancelled: (next() % 10) as u8,
                    price: (next() % 100_000) as u32,
                    approved_day: (next() % 200) as u8,
                    preferred_vendor: next() % 3 != 0,
                })
                .collect();
            let orders = (0..(next() % 5))
                .map(|_| SoSpec {
                    lifecycle: (next() % 6) as u8,
                    place: (next() % 3) as u8,
                    boxed: next() % 2 == 0,
                    ordered: (next() % 20) as u8,
                    delivered: (next() % 20) as u8,
                    returned: (next() % 10) as u8,
                    cancelled: (next() % 10) as u8,
                    reserve: next() % 2 == 0,
                })
                .collect();
            out.push(P13Scenario {
                physical: (next() % 60) as u8,
                reserved: (next() % 30) as u8,
                point: (next() % 80) as u8,
                qty: (next() % 25) as u8,
                pos,
                orders,
                preferred: next() % 4 != 0,
                lead_time: (next() % 366) as u16,
            });
        }
        out
    }
}

async fn seed_po(reg: &DbRegistry, t: &Tenant, w: &World, f: &Fresh, spec: &PoSpec) -> (Uuid, u32) {
    let po = Uuid::new_v4();
    let n = w.next();
    let cmd = Uuid::new_v4();
    let vendor = if spec.preferred_vendor {
        f.vendor
    } else {
        f.other_vendor
    };
    let unit = Unit::from_index(spec.unit);
    let price = format!("{}.{:04}", spec.price / 10_000, spec.price % 10_000);
    let day = spec.approved_day;
    exec(
        reg,
        t,
        &format!(
            "INSERT INTO proc_purchase_orders (po_id, entity_id, book_id, party_id, po_ref, \
               po_ref_norm, currency, committed_total, committed_amount, lifecycle, created_command_id) \
             VALUES ('{po}', '{e}', '{book}', '{vendor}', 'PO-TA-{n}', 'PO-TA-{n}', 'EUR', 1, 1, '{lifecycle}', '{cmd}'); \
             INSERT INTO proc_po_lines (po_line_id, entity_id, po_id, seq, line_kind, description, \
               catalog_item_id, uom_code, ordered_qty, unit_price, extended_amount, received_qty, \
               returned_qty, cancelled_qty, receivable_ceiling) \
             VALUES ('{}', '{e}', '{po}', 1, 'GOODS', 'Turnaround line', '{catalog}', '{uom}', \
               {ordered}, {price}, round({ordered} * {price}::numeric, 4), {received}, {returned}, \
               {cancelled}, {ordered}); \
             INSERT INTO proc_po_events (event_id, entity_id, po_id, seq, kind, command_id, created_at) \
             VALUES ('{}', '{e}', '{po}', 1, 'APPROVED', '{cmd}', \
               TIMESTAMPTZ '2026-01-01 12:00:00+00' + INTERVAL '{day} days')",
            Uuid::new_v4(),
            Uuid::new_v4(),
            e = w.entity,
            book = w.book,
            lifecycle = PO_LIFECYCLES[usize::from(spec.lifecycle)],
            catalog = f.catalog,
            uom = unit.code(),
            ordered = spec.ordered,
            received = spec.received,
            returned = spec.returned,
            cancelled = spec.cancelled,
        ),
    )
    .await;
    (po, n)
}

/// Returns the reservation's outstanding base quantity when one was made.
async fn seed_order(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    f: &Fresh,
    spec: &SoSpec,
) -> Option<Decimal> {
    let order = Uuid::new_v4();
    let line = Uuid::new_v4();
    let n = w.next();
    let cmd = Uuid::new_v4();
    let place = match Where::from_index(spec.place) {
        Where::Here => format!("'{}'", f.here),
        Where::There => format!("'{}'", f.there),
        Where::Nowhere => "NULL".to_string(),
    };
    let lifecycle = SO_LIFECYCLES[usize::from(spec.lifecycle)];
    exec(
        reg,
        t,
        &format!(
            "INSERT INTO sales_orders (sales_order_id, entity_id, book_id, party_id, order_date, \
               currency, warehouse_id, lifecycle, reserve_stock, ordered_total, created_command_id, \
               created_by_kind, created_by_id) \
             VALUES ('{order}', '{e}', '{book}', '{customer}', DATE '2026-06-01', 'EUR', {place}, \
               'DRAFT', false, 1, '{cmd}', 'USER', '{cmd}'); \
             INSERT INTO sales_order_lines (sales_line_id, entity_id, sales_order_id, seq, \
               catalog_item_id, inv_item_id, description, uom_code, ordered_qty, base_qty_per_uom, \
               unit_price, extended_amount, delivered_qty, returned_qty, cancelled_qty) \
             VALUES ('{line}', '{e}', '{order}', 1, '{catalog}', '{item}', 'Turnaround line', '{uom}', \
               {ordered}, {per}, 5, {ordered} * 5, {delivered}, {returned}, {cancelled})",
            e = w.entity,
            book = w.book,
            customer = f.customer,
            catalog = f.catalog,
            item = f.item,
            uom = if spec.boxed { "BOX" } else { "EA" },
            ordered = spec.ordered,
            per = spec.per(),
            delivered = spec.delivered,
            returned = spec.returned,
            cancelled = spec.cancelled,
        ),
    )
    .await;
    // A reservation belongs to an open order placed at the warehouse that holds
    // the stock; it is taken while the order is still a draft, as at confirm.
    let mut held = None;
    if spec.reserve && spec.is_open() && Where::from_index(spec.place) == Where::Here {
        let available: i64 = scalar(
            reg,
            t,
            &format!(
                "SELECT COALESCE(SUM(qty_physical - qty_reserved), 0) FROM inv_stock_balances \
                 WHERE item_id = '{}' AND warehouse_id = '{}'",
                f.item, f.here
            ),
        )
        .await
        .parse::<Decimal>()
        .unwrap()
        .trunc()
        .to_string()
        .parse()
        .unwrap();
        let qty = spec.outstanding_base().min(available);
        if qty > 0 {
            let r = committed(
                &service::reserve(
                    reg,
                    &t.ctx,
                    &format!("ta-reserve-{n}"),
                    ReserveSpec {
                        item_id: f.item,
                        warehouse_id: f.here,
                        location_id: None,
                        qty: dec(qty),
                        uom: None,
                        source_document_id: None,
                        expires_on: None,
                    },
                )
                .await,
                "reserve for an order",
            );
            let reservation = r["reservation"]["reservation_id"]
                .as_str()
                .unwrap()
                .to_string();
            exec(
                reg,
                t,
                &format!(
                    "UPDATE sales_order_lines SET reservation_id = '{reservation}', \
                       row_version = row_version + 1 WHERE sales_line_id = '{line}'"
                ),
            )
            .await;
            held = Some(dec(qty));
        }
    }
    // Walk the lifecycle along the edges the guard allows.
    let steps: &[&str] = match lifecycle {
        "DRAFT" => &[],
        "CONFIRMED" => &["CONFIRMED"],
        "PARTIALLY_DELIVERED" => &["CONFIRMED", "PARTIALLY_DELIVERED"],
        "DELIVERED" => &["CONFIRMED", "DELIVERED"],
        "CLOSED" => &["CONFIRMED", "PARTIALLY_DELIVERED", "CLOSED"],
        _ => &["CANCELLED"],
    };
    for step in steps {
        let extra = match *step {
            "CONFIRMED" => format!(
                ", order_number = 'SO-TA-{n}', confirmed_at = NOW(), confirmed_command_id = '{cmd}'"
            ),
            "CLOSED" => format!(", closed_at = NOW(), closed_command_id = '{cmd}'"),
            _ => String::new(),
        };
        exec(
            reg,
            t,
            &format!(
                "UPDATE sales_orders SET lifecycle = '{step}', row_version = row_version + 1{extra} \
                 WHERE sales_order_id = '{order}'"
            ),
        )
        .await;
    }
    held
}

/// What the glossary says one (item, warehouse) shows.
enum Expected {
    Exception,
    Line {
        projected: Decimal,
        suggested: Option<Decimal>,
        price: Option<Decimal>,
    },
}

/// The expectation for one warehouse, by the glossary and requirement 6.2 and
/// independent of the SQL.
fn expect_for(
    sc: &P13Scenario,
    pos: &[(Uuid, PoSpec)],
    place: Where,
    physical: i64,
    reserved: i64,
    order_reserved: &[Option<Decimal>],
) -> Expected {
    // On order: submitted, approved or part received, in base units.
    let mut on_order = 0i64;
    for (_, p) in pos {
        let life = PO_LIFECYCLES[usize::from(p.lifecycle)];
        if OPEN_PO.contains(&life) && p.outstanding() > 0 {
            match Unit::from_index(p.unit).per_base() {
                Some(per) => on_order += p.outstanding() * per,
                None => return Expected::Exception,
            }
        }
    }
    // Sales demand not yet reserved, for orders placed here or nowhere.
    let mut demand = Decimal::ZERO;
    for (i, o) in sc.orders.iter().enumerate() {
        let here = match Where::from_index(o.place) {
            Where::Nowhere => true,
            p => p == place,
        };
        if o.is_open() && here {
            let held = order_reserved[i].unwrap_or(Decimal::ZERO);
            demand += (dec(o.outstanding_base()) - held).max(Decimal::ZERO);
        }
    }
    let projected = dec(physical) - dec(reserved) + dec(on_order) - demand;
    let point = dec(i64::from(sc.point));
    let qty = dec(i64::from(sc.qty));
    let suggested = if projected > point {
        None
    } else {
        let mut k = 1i64;
        while projected + qty * dec(k) <= point {
            k += 1;
        }
        Some(qty * dec(k))
    };
    // The price: the newest approved order of the preferred vendor.
    let price = if sc.preferred {
        pos.iter()
            .filter(|(_, p)| p.preferred_vendor)
            .filter(|(_, p)| PRICED_PO.contains(&PO_LIFECYCLES[usize::from(p.lifecycle)]))
            .max_by_key(|(id, p)| (p.approved_day, *id))
            .and_then(|(_, p)| {
                let price = Decimal::new(i64::from(p.price), 4);
                match Unit::from_index(p.unit).per_base() {
                    Some(1) => Some(price),
                    Some(per) => {
                        let converted = (price / dec(per)).round_dp(4);
                        (converted * dec(per) == price).then_some(converted)
                    }
                    None => None,
                }
            })
    } else {
        None
    };
    Expected::Line {
        projected,
        suggested,
        price,
    }
}

/// Property 13: Projected available and price source.
///
/// For generated stock, reservations, open purchase orders and open sales
/// orders, `reorder_suggestions` computes projected available as in the
/// glossary: physical less reserved, plus what is on order (submitted, approved
/// or part received lines, in the base unit), less the sales demand that holds no
/// reservation. At or below the reorder point it suggests the smallest whole
/// multiple of the reorder quantity that lifts projected available above the
/// point. The last price comes only from purchase orders a person approved
/// (`APPROVED`, `PARTIALLY_RECEIVED`, `RECEIVED`, `CLOSED`) of the preferred
/// vendor; a newer draft, submitted, rejected or cancelled order, or another
/// vendor's order, never changes it. An item with an open order line in a unit it
/// cannot convert is listed as an exception, not skipped.
///
/// Validates: Requirements 6.2, 6.4.
pub async fn p13_case(reg: &DbRegistry, t: &Tenant, w: &World, sc: &P13Scenario) {
    let sc = sc.normalised();
    let f = fresh(reg, t, w).await;
    let n = w.next();
    // Stock at the first warehouse, and an earmark that is not an order's.
    if sc.physical > 0 {
        committed(
            &receive(
                reg,
                t,
                f.item,
                f.here,
                i64::from(sc.physical),
                w.book,
                &format!("p13-{n}-stock"),
            )
            .await,
            "stock",
        );
    }
    let mut reserved = 0i64;
    let plain = i64::from(sc.reserved).min(i64::from(sc.physical));
    if plain > 0 {
        committed(
            &service::reserve(
                reg,
                &t.ctx,
                &format!("p13-{n}-plain"),
                ReserveSpec {
                    item_id: f.item,
                    warehouse_id: f.here,
                    location_id: None,
                    qty: dec(plain),
                    uom: None,
                    source_document_id: None,
                    expires_on: None,
                },
            )
            .await,
            "earmark",
        );
        reserved += plain;
    }
    let mut pos = Vec::new();
    for spec in &sc.pos {
        let (id, _) = seed_po(reg, t, w, &f, spec).await;
        pos.push((id, spec.clone()));
    }
    let mut order_reserved = Vec::new();
    for spec in &sc.orders {
        let held = seed_order(reg, t, w, &f, spec).await;
        if let Some(h) = held {
            reserved += h.trunc().to_string().parse::<i64>().unwrap();
        }
        order_reserved.push(held);
    }
    // One rule in each warehouse.
    let vendor = sc.preferred.then_some(f.vendor);
    for (label, wh) in [("here", f.here), ("there", f.there)] {
        committed(
            &set_rule(
                reg,
                &t.ctx,
                &format!("p13-{n}-{label}"),
                f.item,
                wh,
                0,
                Some(rule(
                    &sc.point.to_string(),
                    &sc.qty.to_string(),
                    i32::from(sc.lead_time),
                    vendor,
                )),
            )
            .await,
            "rule",
        );
    }
    let report = reorder(reg, t, None, Some(f.item)).await;
    assert_eq!(
        report.lines.len() + report.exceptions.len(),
        2,
        "one answer per rule: {report:?}"
    );
    for (wh, place, physical, held) in [
        (f.here, Where::Here, i64::from(sc.physical), reserved),
        (f.there, Where::There, 0, 0),
    ] {
        let expected = expect_for(&sc, &pos, place, physical, held, &order_reserved);
        let line = report.lines.iter().find(|l| l.warehouse_id == wh);
        let exception = report.exceptions.iter().find(|e| e.warehouse_id == wh);
        match expected {
            Expected::Exception => {
                assert!(line.is_none(), "an exception is not also a line: {sc:?}");
                let e = exception.unwrap_or_else(|| panic!("an exception was expected: {sc:?}"));
                assert_eq!(e.reason, "unit_not_convertible");
                assert_eq!(e.units, vec!["PALLET".to_string()]);
            }
            Expected::Line {
                projected,
                suggested,
                price,
            } => {
                assert!(exception.is_none(), "no exception was expected: {sc:?}");
                let l = line.unwrap_or_else(|| panic!("a line was expected: {sc:?}"));
                assert_eq!(l.projected, projected, "projected available: {sc:?}");
                assert_eq!(l.suggested_qty, suggested, "the suggestion: {sc:?}");
                assert_eq!(l.last_price, price, "the last price: {sc:?}");
                assert_eq!(l.currency.is_some(), price.is_some());
                assert_eq!(l.reorder_point, dec(i64::from(sc.point)));
                assert_eq!(l.reorder_qty, dec(i64::from(sc.qty)));
                assert_eq!(l.lead_time_days, i32::from(sc.lead_time));
                assert_eq!(l.rule_version, 1);
                assert_eq!(l.uom, "EA");
                assert_eq!(l.preferred_vendor_party_id, vendor);
                assert_eq!(l.vendor_name.is_some(), sc.preferred);
                assert_eq!(l.physical, dec(physical));
                assert_eq!(l.reserved, dec(held));
            }
        }
    }
    // Narrowed to one warehouse, the report holds only that warehouse.
    let narrowed = reorder(reg, t, Some(f.there), Some(f.item)).await;
    assert!(narrowed.lines.iter().all(|l| l.warehouse_id == f.there));
    assert!(narrowed
        .exceptions
        .iter()
        .all(|e| e.warehouse_id == f.there));
}

/// The price source in particular, pinned: a newer order that is not approved
/// never changes the price, and an approved newer one does.
pub async fn s10_price_comes_only_from_approved_orders(reg: &DbRegistry, t: &Tenant, w: &World) {
    let f = fresh(reg, t, w).await;
    let n = w.next();
    committed(
        &set_rule(
            reg,
            &t.ctx,
            &format!("s10p-{n}"),
            f.item,
            f.here,
            0,
            Some(rule("5", "10", 4, Some(f.vendor))),
        )
        .await,
        "rule",
    );
    let po = |lifecycle: u8, day: u8, price: u32, preferred: bool| PoSpec {
        lifecycle,
        unit: 0,
        ordered: 10,
        received: 0,
        returned: 0,
        cancelled: 0,
        price,
        approved_day: day,
        preferred_vendor: preferred,
    };
    let price_now = |report: &data::ReorderReport| report.lines[0].last_price;
    assert_eq!(price_now(&reorder(reg, t, None, Some(f.item)).await), None);
    seed_po(reg, t, w, &f, &po(2, 10, 12_500, true)).await;
    assert_eq!(
        price_now(&reorder(reg, t, None, Some(f.item)).await),
        Some(d("1.25"))
    );
    // Newer, but a draft, submitted, rejected, cancelled, or another vendor's.
    for lifecycle in [0u8, 1, 3, 7] {
        seed_po(reg, t, w, &f, &po(lifecycle, 50, 99_000, true)).await;
    }
    seed_po(reg, t, w, &f, &po(2, 60, 77_000, false)).await;
    let report = reorder(reg, t, None, Some(f.item)).await;
    assert_eq!(price_now(&report), Some(d("1.25")));
    assert_eq!(report.lines[0].currency.as_deref(), Some("EUR"));
    // A newer approved order of the preferred vendor takes over.
    seed_po(reg, t, w, &f, &po(5, 70, 15_000, true)).await;
    assert_eq!(
        price_now(&reorder(reg, t, None, Some(f.item)).await),
        Some(d("1.5"))
    );
    // A price in a unit that does not convert exactly is not stated.
    let boxed = PoSpec {
        unit: 1,
        ..po(2, 90, 10_001, true)
    };
    seed_po(reg, t, w, &f, &boxed).await;
    assert_eq!(price_now(&reorder(reg, t, None, Some(f.item)).await), None);
}

// ---------------------------------------------------------------------------
// Turns and days on hand come from the movement spine (6.3, 6.4)
// ---------------------------------------------------------------------------

/// Requirements 6.3 and 6.4: cost of goods sold is the value that left on
/// issues less the value that came back on returns of an issue; goods sent back
/// to a vendor are not cost of goods sold; stock value is the sum of movement
/// values to a date; turns and days on hand follow from them, and a range with no
/// cost of goods sold reads "not enough activity".
pub async fn s10_turnaround_figures_come_from_the_movement_spine(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
) {
    let f = fresh(reg, t, w).await;
    let other = fresh(reg, t, w).await;
    let n = w.next();
    let book = w.book;
    let stock = |item: Uuid, warehouse: Uuid, qty: i64, cost: i64, on: &str, key: String| {
        let on = on.to_string();
        async move {
            committed(
                &service::receipt(
                    reg,
                    &t.ctx,
                    &key,
                    ReceiptSpec {
                        item_id: item,
                        warehouse_id: warehouse,
                        location_id: None,
                        qty: dec(qty),
                        uom: None,
                        unit_cost: dec(cost),
                        offset_account_number: "2999".into(),
                        accounting_date: account_date(&on),
                        book_id: book,
                        source_document_id: None,
                        source_line_id: None,
                        is_return: false,
                        exact_value: None,
                        source_movement_id: None,
                        slot: None,
                    },
                )
                .await,
                "receipt",
            )
        }
    };
    // 100 units at 10 on the 15th: value 1000.
    stock(f.item, f.here, 100, 10, "2026-06-15", format!("s10t-{n}-a")).await;
    // Another item and another warehouse of the same item: never counted when
    // the figures are narrowed to this one.
    stock(
        other.item,
        other.here,
        500,
        10,
        "2026-06-15",
        format!("s10t-{n}-o"),
    )
    .await;
    stock(f.item, f.there, 50, 10, "2026-06-15", format!("s10t-{n}-t")).await;
    // 40 units leave on the 20th.
    let issued = committed(
        &service::issue(
            reg,
            &t.ctx,
            &format!("s10t-{n}-issue"),
            IssueSpec {
                item_id: f.item,
                warehouse_id: f.here,
                location_id: None,
                qty: dec(40),
                uom: None,
                reservation_id: None,
                accounting_date: account_date("2026-06-20"),
                book_id: book,
                source_document_id: None,
                source_line_id: None,
                is_return: false,
                offset_account_number: None,
                slot: None,
            },
        )
        .await,
        "issue",
    );
    assert_eq!(issued["movement"]["value_delta"], "-400.0000");
    let issue_movement: Uuid = issued["movement"]["movement_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    // 10 come back on the 22nd, sourced from the issue (a delivery return), and
    // 2 come back with no source (not a return of an issue).
    committed(
        &service::receipt(
            reg,
            &t.ctx,
            &format!("s10t-{n}-return"),
            ReceiptSpec {
                item_id: f.item,
                warehouse_id: f.here,
                location_id: None,
                qty: dec(10),
                uom: None,
                unit_cost: dec(10),
                offset_account_number: "5100".into(),
                accounting_date: account_date("2026-06-22"),
                book_id: book,
                source_document_id: None,
                source_line_id: None,
                is_return: true,
                exact_value: Some(dec(100)),
                source_movement_id: Some(issue_movement),
                slot: None,
            },
        )
        .await,
        "return of an issue",
    );
    committed(
        &service::receipt(
            reg,
            &t.ctx,
            &format!("s10t-{n}-orphan"),
            ReceiptSpec {
                item_id: f.item,
                warehouse_id: f.here,
                location_id: None,
                qty: dec(2),
                uom: None,
                unit_cost: dec(10),
                offset_account_number: "5100".into(),
                accounting_date: account_date("2026-06-23"),
                book_id: book,
                source_document_id: None,
                source_line_id: None,
                is_return: true,
                exact_value: None,
                source_movement_id: None,
                slot: None,
            },
        )
        .await,
        "return with no source",
    );
    // Five go back to a vendor on the 25th: a movement of its own kind.
    exec(
        reg,
        t,
        &format!(
            "INSERT INTO inv_stock_movements (movement_id, entity_id, item_id, warehouse_id, \
               location_id, seq, kind, qty_delta, value_delta, unit_cost, qty_after, value_after, \
               accounting_date, book_id, costing_policy_id, command_id) \
             SELECT '{}', entity_id, item_id, warehouse_id, location_id, 1000, 'VENDOR_RETURN', \
               -5, -50, unit_cost, 0, 0, DATE '2026-06-25', book_id, costing_policy_id, command_id \
             FROM inv_stock_movements WHERE item_id = '{}' AND warehouse_id = '{}' AND seq = 1",
            Uuid::new_v4(),
            f.item,
            f.here
        ),
    )
    .await;
    // 20 more arrive on the 28th at 10.
    stock(f.item, f.here, 20, 10, "2026-06-28", format!("s10t-{n}-b")).await;

    // Opening before the 16th is 1000; closing on the 30th is
    // 1000 - 400 + 100 + 20 - 50 + 200 = 870. Cost of goods sold is 400 - 100.
    let june = turnaround_for(
        reg,
        t,
        "2026-06-16",
        "2026-06-30",
        Some(f.item),
        Some(f.here),
    )
    .await
    .expect("figures");
    assert_eq!(june.days, 15);
    assert_eq!(june.cogs, d("300.0000"));
    assert_eq!(june.opening_value, d("1000.0000"));
    assert_eq!(june.closing_value, d("870.0000"));
    assert_eq!(june.average_value, d("935.0000"));
    // 300 / 935 = 0.3208, and 15 x 935 / 300 = 46.75, a tie that goes to even.
    assert_eq!(june.turns, Some(d("0.32")));
    assert_eq!(june.days_on_hand, Some(d("46.8")));

    // Opening is zero before the stock arrived: 300 / 435 = 0.6897, 16 x 435 / 300.
    let from_receipt = turnaround_for(
        reg,
        t,
        "2026-06-15",
        "2026-06-30",
        Some(f.item),
        Some(f.here),
    )
    .await
    .unwrap();
    assert_eq!(from_receipt.opening_value, d("0.0000"));
    assert_eq!(from_receipt.turns, Some(d("0.69")));
    assert_eq!(from_receipt.days_on_hand, Some(d("23.2")));

    // Narrowed to the item alone it also holds the other warehouse's 500.
    let both = turnaround_for(reg, t, "2026-06-16", "2026-06-30", Some(f.item), None)
        .await
        .unwrap();
    assert_eq!(both.cogs, d("300.0000"));
    assert_eq!(both.opening_value, d("1500.0000"));
    assert_eq!(both.closing_value, d("1370.0000"));
    // Narrowed to the warehouse alone it also holds the other item.
    let site = turnaround_for(reg, t, "2026-06-16", "2026-06-30", None, Some(f.here))
        .await
        .unwrap();
    assert_eq!(site.cogs, d("300.0000"));
    assert_eq!(site.opening_value, d("1000.0000"));

    // Before any stock existed, or when only a return falls in the range, there is
    // not enough activity: never zero, never infinity.
    for (from, to) in [("2026-06-01", "2026-06-14"), ("2026-06-21", "2026-06-24")] {
        let quiet = turnaround_for(reg, t, from, to, Some(f.item), Some(f.here))
            .await
            .unwrap();
        assert_eq!(quiet.turns, None, "{from} to {to}");
        assert_eq!(quiet.days_on_hand, None, "{from} to {to}");
    }
    let before_stock = turnaround_for(
        reg,
        t,
        "2026-06-01",
        "2026-06-14",
        Some(f.item),
        Some(f.here),
    )
    .await
    .unwrap();
    assert_eq!(before_stock.cogs, d("0.0000"));
    assert_eq!(before_stock.closing_value, d("0.0000"));

    // A range runs from one day to ten years, forwards.
    for (from, to, reason) in [
        ("2026-06-30", "2026-06-29", "range_invalid"),
        ("2010-01-01", "2026-06-30", "range_too_long"),
    ] {
        let r = turnaround_for(reg, t, from, to, None, None).await;
        assert_eq!(r.unwrap_err().reason(), reason);
    }
    // The figures are read from the spine alone, never from the journals a
    // manual entry to a stock account could move.
    assert!(!data::Q_TURNAROUND_TOTALS.contains("journal"));
    assert!(!data::Q_TURNAROUND_TOTALS.contains("chart_of_accounts"));
}

// ---------------------------------------------------------------------------
// Stock aging (6.3)
// ---------------------------------------------------------------------------

/// Requirement 6.3, aging: under weighted-average costing the on-hand quantity is
/// assigned to the most recent receipts first and aged by whole days into 0-30,
/// 31-60, 61-90, 91-180 and over 180; the buckets add up to what is on hand,
/// quantity and value, exactly; stock that is all gone is not listed; and only
/// the caller's entity is read.
pub async fn s10_stock_aging_assigns_the_newest_receipts_first(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
) {
    let f = fresh(reg, t, w).await;
    let n = w.next();
    let book = w.book;
    let receive_on = |item: Uuid,
                      warehouse: Uuid,
                      qty: i64,
                      cost: i64,
                      on: &'static str,
                      key: String| async move {
        committed(
            &service::receipt(
                reg,
                &t.ctx,
                &key,
                ReceiptSpec {
                    item_id: item,
                    warehouse_id: warehouse,
                    location_id: None,
                    qty: dec(qty),
                    uom: None,
                    unit_cost: dec(cost),
                    offset_account_number: "2999".into(),
                    accounting_date: account_date(on),
                    book_id: book,
                    source_document_id: None,
                    source_line_id: None,
                    is_return: false,
                    exact_value: None,
                    source_movement_id: None,
                    slot: None,
                },
            )
            .await,
            "receipt",
        )
    };
    // 100 at 10, 50 at 12 and 30 at 14: 180 units worth 2020. 120 are issued, so
    // 60 remain, assigned to the 30 newest and 30 of the next.
    receive_on(f.item, f.here, 100, 10, "2026-06-01", format!("s10a-{n}-1")).await;
    receive_on(f.item, f.here, 50, 12, "2026-06-05", format!("s10a-{n}-2")).await;
    receive_on(f.item, f.here, 30, 14, "2026-06-10", format!("s10a-{n}-3")).await;
    committed(
        &service::issue(
            reg,
            &t.ctx,
            &format!("s10a-{n}-issue"),
            IssueSpec {
                item_id: f.item,
                warehouse_id: f.here,
                location_id: None,
                qty: dec(120),
                uom: None,
                reservation_id: None,
                accounting_date: account_date("2026-06-12"),
                book_id: book,
                source_document_id: None,
                source_line_id: None,
                is_return: false,
                offset_account_number: None,
                slot: None,
            },
        )
        .await,
        "issue",
    );
    let value: Decimal = scalar(
        reg,
        t,
        &format!(
            "SELECT value FROM inv_stock_balances WHERE item_id = '{}' AND warehouse_id = '{}'",
            f.item, f.here
        ),
    )
    .await
    .parse()
    .unwrap();
    // Gone entirely: never listed.
    receive_on(
        f.item,
        f.there,
        5,
        10,
        "2026-06-01",
        format!("s10a-{n}-gone"),
    )
    .await;
    committed(
        &service::issue(
            reg,
            &t.ctx,
            &format!("s10a-{n}-gone-issue"),
            IssueSpec {
                item_id: f.item,
                warehouse_id: f.there,
                location_id: None,
                qty: dec(5),
                uom: None,
                reservation_id: None,
                accounting_date: account_date("2026-06-02"),
                book_id: book,
                source_document_id: None,
                source_line_id: None,
                is_return: false,
                offset_account_number: None,
                slot: None,
            },
        )
        .await,
        "issue the lot",
    );
    // Read on 8 September: the 30 newest units (received on 10 June) are 90 days
    // old and the other 30 (received on 5 June) are 95.
    let report = aging_for(reg, t, "2026-09-08", Some(f.item), None).await;
    assert_eq!(report.as_of, date("2026-09-08"));
    assert_eq!(report.rows.len(), 1, "only stock that is on hand is listed");
    let row = &report.rows[0];
    assert_eq!(row.warehouse_id, f.here);
    assert_eq!(row.qty_on_hand, d("60"));
    assert_eq!(row.value_on_hand, value);
    assert_eq!(row.aged.qty[2], d("30"));
    assert_eq!(row.aged.qty[3], d("30"));
    for bucket in [0usize, 1, 4] {
        assert_eq!(row.aged.qty[bucket], Decimal::ZERO, "bucket {bucket}");
        assert_eq!(row.aged.value[bucket], Decimal::ZERO, "bucket {bucket}");
    }
    let total: Decimal = row.aged.value.iter().sum();
    assert_eq!(total, value, "the buckets add up to the value, to the cent");
    let half = value / dec(2);
    assert!(
        (row.aged.value[2] - half).abs() <= d("0.0001"),
        "{:?}",
        row.aged.value
    );
    assert_eq!(report.totals.qty, row.aged.qty);
    assert_eq!(report.totals.value, row.aged.value);

    // The edges of every bucket: one unit received on 15 June, read on the day
    // that makes it exactly this many days old.
    let edges = fresh(reg, t, w).await;
    receive_on(
        edges.item,
        edges.here,
        1,
        10,
        "2026-06-15",
        format!("s10a-{n}-edge"),
    )
    .await;
    let received = date("2026-06-15");
    for (age, bucket) in [
        (0, 0),
        (30, 0),
        (31, 1),
        (60, 1),
        (61, 2),
        (90, 2),
        (91, 3),
        (180, 3),
        (181, 4),
        (4000, 4),
    ] {
        let today = (received + chrono::Duration::days(age)).to_string();
        let report = aging_for(reg, t, &today, Some(edges.item), Some(edges.here)).await;
        let row = &report.rows[0];
        for (i, qty) in row.aged.qty.iter().enumerate() {
            let expected = if i == bucket { dec(1) } else { Decimal::ZERO };
            assert_eq!(*qty, expected, "age {age}, bucket {i}");
        }
        assert_eq!(row.aged.value[bucket], d("10.0000"), "age {age}");
    }
    // A receipt dated after the day the figures are read is not older than new.
    let early = aging_for(reg, t, "2026-06-01", Some(edges.item), Some(edges.here)).await;
    assert_eq!(early.rows[0].aged.qty[0], dec(1));

    // Another entity's stock in the same tenant is never read.
    let other = foreign(reg, t, w).await;
    let everyone = aging_for(reg, t, "2026-06-30", None, None).await;
    assert!(everyone.rows.iter().all(|r| r.item_id != other.item));
}

// ---------------------------------------------------------------------------
// Order and purchase cycles (6.3)
// ---------------------------------------------------------------------------

/// A delivery of an order line on a date, from a warehouse.
struct Delivery {
    line: Uuid,
    date: &'static str,
    qty: i64,
    warehouse: Uuid,
    is_return: bool,
}

async fn seed_delivery_order(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    f: &Fresh,
    order_date: &str,
    lines: &[(Uuid, i64, i64)],
    deliveries: &[Delivery],
) {
    let order = Uuid::new_v4();
    let n = w.next();
    let cmd = Uuid::new_v4();
    exec(
        reg,
        t,
        &format!(
            "INSERT INTO sales_orders (sales_order_id, entity_id, book_id, party_id, order_date, \
               currency, lifecycle, ordered_total, created_command_id, created_by_kind, created_by_id) \
             VALUES ('{order}', '{}', '{}', '{}', DATE '{order_date}', 'EUR', 'DRAFT', 1, '{cmd}', 'USER', '{cmd}')",
            w.entity, w.book, f.customer
        ),
    )
    .await;
    for (i, (line, ordered, cancelled)) in lines.iter().enumerate() {
        exec(
            reg,
            t,
            &format!(
                "INSERT INTO sales_order_lines (sales_line_id, entity_id, sales_order_id, seq, \
                   catalog_item_id, inv_item_id, description, ordered_qty, base_qty_per_uom, \
                   unit_price, extended_amount, cancelled_qty) \
                 VALUES ('{line}', '{}', '{order}', {}, '{}', '{}', 'Cycle line', {ordered}, 1, 5, \
                   {ordered} * 5, {cancelled})",
                w.entity,
                i + 1,
                f.catalog,
                f.item
            ),
        )
        .await;
    }
    exec(
        reg,
        t,
        &format!(
            "UPDATE sales_orders SET lifecycle = 'CONFIRMED', order_number = 'SO-CY-{n}', \
               confirmed_at = NOW(), confirmed_command_id = '{cmd}', row_version = row_version + 1 \
             WHERE sales_order_id = '{order}'"
        ),
    )
    .await;
    let mut first_delivery: HashMap<Uuid, (Uuid, Uuid)> = HashMap::new();
    for (i, dv) in deliveries.iter().enumerate() {
        let delivery = Uuid::new_v4();
        let line_row = Uuid::new_v4();
        let seq = i + 1;
        let returns = if dv.is_return {
            let (d_id, l_id) = first_delivery[&dv.line];
            (format!("'{d_id}'"), format!("'{l_id}'"))
        } else {
            ("NULL".to_string(), "NULL".to_string())
        };
        exec(
            reg,
            t,
            &format!(
                "INSERT INTO sales_deliveries (delivery_id, entity_id, source_kind, sales_order_id, \
                   doc_kind, returns_delivery_id, delivery_ref, delivery_date, warehouse_id, book_id, \
                   created_command_id) \
                 VALUES ('{delivery}', '{}', 'SALES_ORDER', '{order}', '{kind}', {}, 'D-{n}-{seq}', \
                   DATE '{}', '{}', '{}', '{cmd}'); \
                 INSERT INTO sales_delivery_lines (delivery_line_id, entity_id, delivery_id, seq, \
                   sales_line_id, qty, returns_delivery_line_id) \
                 VALUES ('{line_row}', '{}', '{delivery}', 1, '{}', {}, {})",
                w.entity,
                returns.0,
                dv.date,
                dv.warehouse,
                w.book,
                w.entity,
                dv.line,
                dv.qty,
                returns.1,
                kind = if dv.is_return { "RETURN" } else { "DELIVERY" },
            ),
        )
        .await;
        first_delivery
            .entry(dv.line)
            .or_insert((delivery, line_row));
    }
}

/// Requirement 6.3, order to delivery: the days from the sales-order date to the
/// delivery that completed each line (the first after which the gross quantity
/// delivered reached the quantity ordered less what was cancelled), with the
/// count, the average, the median and the slowest, overall and per stock item.
/// Returns do not undo a completion, and a line that is not complete is not
/// counted.
pub async fn s10_order_cycle_counts_the_delivery_that_completed_each_line(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
) {
    let f = fresh(reg, t, w).await;
    let g = fresh(reg, t, w).await;
    let id = Uuid::new_v4;
    let (l1, l2, l3, l4, l5, l6) = (id(), id(), id(), id(), id(), id());
    let delivery = |line, date, qty, warehouse, is_return| Delivery {
        line,
        date,
        qty,
        warehouse,
        is_return,
    };
    // Order of 1 June: l1 (10) completes on the 9th in two deliveries, l2 (5) on
    // the 3rd from the other warehouse, l3 (5) has only 3 so far, l4 (8, 3
    // cancelled) completes at 5 on the 20th, l5 (4) completes on the 7th and is
    // returned on the 8th.
    seed_delivery_order(
        reg,
        t,
        w,
        &f,
        "2026-06-01",
        &[(l1, 10, 0), (l2, 5, 0), (l3, 5, 0), (l4, 8, 3), (l5, 4, 0)],
        &[
            delivery(l1, "2026-06-05", 4, f.here, false),
            delivery(l1, "2026-06-09", 6, f.here, false),
            delivery(l2, "2026-06-03", 5, f.there, false),
            delivery(l3, "2026-06-04", 3, f.here, false),
            delivery(l4, "2026-06-20", 5, f.here, false),
            delivery(l5, "2026-06-07", 4, f.here, false),
            delivery(l5, "2026-06-08", 4, f.here, true),
        ],
    )
    .await;
    // Another item, ordered on the 10th and delivered on the 12th.
    seed_delivery_order(
        reg,
        t,
        w,
        &g,
        "2026-06-10",
        &[(l6, 2, 0)],
        &[delivery(l6, "2026-06-12", 2, g.here, false)],
    )
    .await;

    // The slice by item.
    let by_item = order_cycle_for(reg, t, "2026-06-01", "2026-06-30", Some(f.item), None).await;
    let stats = by_item.overall.as_ref().expect("lines completed");
    // Days: l1 8, l2 2, l4 19, l5 6.
    assert_eq!(stats.count, 4);
    assert_eq!(stats.average, d("8.8")); // 35 / 4 = 8.75, a tie that goes to even
    assert_eq!(stats.median, d("7.0"));
    assert_eq!(stats.slowest, 19);
    assert_eq!(by_item.groups.len(), 1);
    assert_eq!(by_item.groups[0].item_id, Some(f.item));
    assert!(by_item.groups[0].declared_lead_time_min_days.is_none());

    // Overall, per item and in sku order.
    let all = order_cycle_for(reg, t, "2026-06-01", "2026-06-30", None, None).await;
    assert_eq!(all.overall.as_ref().unwrap().count, 5);
    assert_eq!(all.groups.len(), 2);
    let (first, second) = (&all.groups[0], &all.groups[1]);
    assert!(first.sku < second.sku);
    let g_group = all
        .groups
        .iter()
        .find(|x| x.item_id == Some(g.item))
        .unwrap();
    assert_eq!(g_group.stats.count, 1);
    assert_eq!(g_group.stats.slowest, 2);

    // Only the lines completed in the range count.
    let early = order_cycle_for(reg, t, "2026-06-01", "2026-06-10", Some(f.item), None).await;
    let early_stats = early.overall.as_ref().unwrap();
    assert_eq!((early_stats.count, early_stats.slowest), (3, 8));
    // Narrowed to a delivery warehouse.
    let there = order_cycle_for(
        reg,
        t,
        "2026-06-01",
        "2026-06-30",
        Some(f.item),
        Some(f.there),
    )
    .await;
    let there_stats = there.overall.as_ref().unwrap();
    assert_eq!((there_stats.count, there_stats.slowest), (1, 2));
    // A range with nothing completed is empty, not zero.
    let none = order_cycle_for(reg, t, "2026-07-01", "2026-07-31", None, None).await;
    assert!(none.overall.is_none());
    assert!(none.groups.is_empty());
    // A range is a forward range of at most ten years.
    let tx = begin(reg, t).await;
    let reversed = data::order_cycle(
        &tx,
        &t.ctx.entity_id(),
        date("2026-06-30"),
        date("2026-06-01"),
        None,
        None,
    )
    .await;
    assert_eq!(reversed.unwrap_err().reason(), "range_invalid");
    tx.rollback().await.ok();
}

/// One receipt document of a purchase-order line.
struct Receipt {
    line: Uuid,
    date: &'static str,
    qty: i64,
    kind: &'static str,
    lifecycle: &'static str,
    /// The warehouse its stock went into, when it was put into stock.
    stocked_at: Option<Uuid>,
}

/// Requirement 6.3, purchase order to receipt: the days from approval of the
/// order to the posted receipt that completed each line, per stock item with the
/// lead time its reorder rules declare. An order that was never approved, a
/// return and a receipt waiting on a tolerance decision do not count.
pub async fn s10_po_cycle_counts_the_receipt_that_completed_each_line(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
) {
    let f = fresh(reg, t, w).await;
    let n = w.next();
    // Declared lead times: 7 days at one warehouse and 10 at the other.
    for (label, wh, lead) in [("a", f.here, 7), ("b", f.there, 10)] {
        committed(
            &set_rule(
                reg,
                &t.ctx,
                &format!("s10c-{n}-{label}"),
                f.item,
                wh,
                0,
                Some(rule("5", "10", lead, None)),
            )
            .await,
            "rule",
        );
    }
    let id = Uuid::new_v4;
    let cmd = id();
    // Three approved orders (approved on 1 June 12:00 UTC), one never approved.
    let mut lines = Vec::new();
    for (i, approved) in [true, true, true, false].into_iter().enumerate() {
        let (po, line) = (id(), id());
        lines.push(line);
        exec(
            reg,
            t,
            &format!(
                "INSERT INTO proc_purchase_orders (po_id, entity_id, book_id, party_id, po_ref, \
                   po_ref_norm, currency, committed_total, committed_amount, lifecycle, created_command_id) \
                 VALUES ('{po}', '{e}', '{}', '{}', 'PO-CY-{n}-{i}', 'PO-CY-{n}-{i}', 'EUR', 1, 1, 'APPROVED', '{cmd}'); \
                 INSERT INTO proc_po_lines (po_line_id, entity_id, po_id, seq, line_kind, description, \
                   catalog_item_id, uom_code, ordered_qty, unit_price, extended_amount, receivable_ceiling) \
                 VALUES ('{line}', '{e}', '{po}', 1, 'GOODS', 'Cycle line', '{}', 'EA', 10, 2, 20, 10)",
                w.book,
                f.vendor,
                f.catalog,
                e = w.entity,
            ),
        )
        .await;
        if approved {
            exec(
                reg,
                t,
                &format!(
                    "INSERT INTO proc_po_events (event_id, entity_id, po_id, seq, kind, command_id, created_at) \
                     VALUES ('{}', '{}', '{po}', 1, 'APPROVED', '{cmd}', TIMESTAMPTZ '2026-06-01 12:00:00+00')",
                    id(),
                    w.entity
                ),
            )
            .await;
        }
    }
    let (l1, l2, l3, never) = (lines[0], lines[1], lines[2], lines[3]);
    let receipt = |line, date, qty, kind, lifecycle, stocked_at| Receipt {
        line,
        date,
        qty,
        kind,
        lifecycle,
        stocked_at,
    };
    let receipts = [
        // l1 completes on the 9th in two receipts (8 days); the second is stocked at here.
        receipt(l1, "2026-06-04", 4, "RECEIPT", "POSTED", None),
        receipt(l1, "2026-06-09", 6, "RECEIPT", "POSTED", Some(f.here)),
        // l2 completes on the 3rd (2 days), stocked at there, and a return follows.
        receipt(l2, "2026-06-03", 10, "RECEIPT", "POSTED", Some(f.there)),
        receipt(l2, "2026-06-05", 10, "RETURN", "POSTED", None),
        // l3: a receipt that waits on a tolerance decision does not count.
        receipt(l3, "2026-06-06", 10, "RECEIPT", "PENDING_TOLERANCE", None),
        // never: received in full, but the order was never approved.
        receipt(never, "2026-06-08", 10, "RECEIPT", "POSTED", None),
    ];
    for (i, r) in receipts.iter().enumerate() {
        let receipt_id = id();
        let line_kind = if r.kind == "RETURN" {
            "GOODS_RETURN"
        } else {
            "GOODS_RECEIPT"
        };
        exec(
            reg,
            t,
            &format!(
                "INSERT INTO proc_receipts (receipt_id, entity_id, po_id, doc_kind, receipt_ref, \
                   ref_norm, doc_date, recorded_by_id, recorded_by_kind, lifecycle, created_command_id) \
                 SELECT '{receipt_id}', '{e}', po_id, '{}', 'R-{n}-{i}', 'R-{n}-{i}', DATE '{}', '{cmd}', \
                   'USER', '{}', '{cmd}' FROM proc_po_lines WHERE po_line_id = '{line}'; \
                 INSERT INTO proc_receipt_lines (receipt_line_id, entity_id, receipt_id, po_line_id, \
                   seq, kind, quantity, unit_price, value_amount) \
                 VALUES ('{}', '{e}', '{receipt_id}', '{line}', 1, '{line_kind}', {}, 2, {} * 2)",
                r.kind,
                r.date,
                r.lifecycle,
                id(),
                r.qty,
                r.qty,
                e = w.entity,
                line = r.line,
            ),
        )
        .await;
        if let Some(wh) = r.stocked_at {
            // The receipt's stock went into this warehouse: a receipt movement bound
            // to the source document the receive command registers for it.
            let doc = id();
            exec(
                reg,
                t,
                &format!(
                    "INSERT INTO inv_source_documents (source_document_id, entity_id, kind, \
                       external_ref, created_command_id) \
                     VALUES ('{doc}', '{}', 'PURCHASE_RECEIPT', 'proc-receipt:{receipt_id}', '{cmd}')",
                    w.entity
                ),
            )
            .await;
            committed(
                &service::receipt(
                    reg,
                    &t.ctx,
                    &format!("s10c-{n}-stock-{i}"),
                    ReceiptSpec {
                        item_id: f.item,
                        warehouse_id: wh,
                        location_id: None,
                        qty: dec(r.qty),
                        uom: None,
                        unit_cost: dec(2),
                        offset_account_number: "2999".into(),
                        accounting_date: account_date(DAY),
                        book_id: w.book,
                        source_document_id: Some(doc),
                        source_line_id: None,
                        is_return: false,
                        exact_value: None,
                        source_movement_id: None,
                        slot: None,
                    },
                )
                .await,
                "stock the receipt",
            );
        }
    }
    let all = po_cycle_for(reg, t, "2026-06-01", "2026-06-30", None, None).await;
    let stats = all.overall.as_ref().expect("lines completed");
    // Days: l1 8, l2 2 (the never-approved order and the pending receipt are out).
    assert_eq!(stats.count, 2);
    assert_eq!(stats.average, d("5.0"));
    assert_eq!(stats.median, d("5.0"));
    assert_eq!(stats.slowest, 8);
    assert_eq!(all.groups.len(), 1);
    let group = &all.groups[0];
    assert_eq!(group.item_id, Some(f.item));
    assert_eq!(group.declared_lead_time_min_days, Some(7));
    assert_eq!(group.declared_lead_time_max_days, Some(10));
    // Only the lines completed in the range count.
    let early = po_cycle_for(reg, t, "2026-06-01", "2026-06-05", Some(f.item), None).await;
    let early_stats = early.overall.as_ref().unwrap();
    assert_eq!((early_stats.count, early_stats.slowest), (1, 2));
    // Narrowed to the warehouse the stock went into.
    let there = po_cycle_for(
        reg,
        t,
        "2026-06-01",
        "2026-06-30",
        Some(f.item),
        Some(f.there),
    )
    .await;
    let there_stats = there.overall.as_ref().unwrap();
    assert_eq!((there_stats.count, there_stats.slowest), (1, 2));
    assert_eq!(
        there.groups[0].declared_lead_time_min_days,
        Some(10),
        "the lead time declared at that warehouse"
    );
    // A range with nothing completed is empty, not zero.
    let none = po_cycle_for(reg, t, "2026-08-01", "2026-08-31", None, None).await;
    assert!(none.overall.is_none());
}

// ---------------------------------------------------------------------------
// The migration (M4)
// ---------------------------------------------------------------------------

/// The migration is idempotent: a second and a third run change nothing, and the
/// guards still hold afterwards.
pub async fn s10_replenishment_migration_is_idempotent(reg: &DbRegistry, t: &Tenant, w: &World) {
    let f = fresh(reg, t, w).await;
    let n = w.next();
    committed(
        &set_rule(
            reg,
            &t.ctx,
            &format!("s10m-{n}"),
            f.item,
            f.here,
            0,
            Some(rule("5", "6", 7, None)),
        )
        .await,
        "rule",
    );
    let before = rule_snapshot(reg, t).await;
    for _ in 0..2 {
        exec(reg, t, M4_SQL).await;
    }
    assert_eq!(rule_snapshot(reg, t).await, before);
    assert!(
        exec_fails(
            reg,
            t,
            &format!(
                "UPDATE inv_replenishment_rules SET row_version = row_version + 2 \
                 WHERE item_id = '{}'",
                f.item
            )
        )
        .await
    );
    assert_eq!(
        scalar(
            reg,
            t,
            "SELECT count(*) FROM pg_indexes WHERE schemaname = current_schema() \
             AND indexname IN ('idx_inv_stock_movements_entity_date', \
               'idx_proc_po_lines_catalog_item', 'idx_sales_order_lines_inv_item')"
        )
        .await,
        "3"
    );
}
