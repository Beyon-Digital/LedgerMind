//! Row access for the inventory lane — every statement goes through
//! `rowutil::stmt` with explicit `::text` casts on non-text columns; the
//! row decoders build typed structs. The per-balance movement ordinal
//! comes from the locked `last_movement_seq` counter — no `MAX()`-based
//! sequencing.

use chrono::{NaiveDate, Utc};
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::error::InventoryError;
use super::rowutil as ru;
use super::types::*;
use crate::finance::context::AccountingDate;

fn dec(raw: String, col: &str) -> Result<Decimal, InventoryError> {
    raw.parse()
        .map_err(|_| InventoryError::dependency(format!("{col}_decode")))
}

fn parse_date(raw: String, col: &str) -> Result<AccountingDate, InventoryError> {
    let naive: NaiveDate = raw
        .parse()
        .map_err(|_| InventoryError::dependency(format!("{col}_decode")))?;
    Ok(AccountingDate::from_naive(naive))
}

fn dec_col(row: &sea_orm::QueryResult, col: &str) -> Result<Decimal, InventoryError> {
    dec(ru::req_str(row, col)?, col)
}

fn opt_dec_col(row: &sea_orm::QueryResult, col: &str) -> Result<Option<Decimal>, InventoryError> {
    ru::opt_str(row, col)?.map(|v| dec(v, col)).transpose()
}

fn bool_col(row: &sea_orm::QueryResult, col: &str) -> Result<bool, InventoryError> {
    row.try_get::<bool>("", col)
        .map_err(InventoryError::storage)
}

// ===========================================================================
// Items / UOM
// ===========================================================================

const ITEM_COLUMNS: &str = "item_id::text AS item_id, entity_id::text AS entity_id, \
     sku, name, base_uom, stock_policy, \
     inventory_account_id::text AS inventory_account_id, \
     cogs_account_id::text AS cogs_account_id, \
     adjustment_account_id::text AS adjustment_account_id, \
     lifecycle, row_version::text AS row_version, created_at, updated_at";

fn decode_item(row: &sea_orm::QueryResult) -> Result<Item, InventoryError> {
    Ok(Item {
        item_id: ru::req_uuid(row, "item_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        sku: ru::req_str(row, "sku")?,
        name: ru::req_str(row, "name")?,
        base_uom: ru::req_str(row, "base_uom")?,
        stock_policy: StockPolicy::parse(&ru::req_str(row, "stock_policy")?)
            .ok_or_else(|| InventoryError::dependency("stock_policy_decode"))?,
        inventory_account_id: ru::req_uuid(row, "inventory_account_id")?,
        cogs_account_id: ru::req_uuid(row, "cogs_account_id")?,
        adjustment_account_id: ru::req_uuid(row, "adjustment_account_id")?,
        lifecycle: ResourceLifecycle::parse(&ru::req_str(row, "lifecycle")?)
            .ok_or_else(|| InventoryError::dependency("lifecycle_decode"))?,
        row_version: ru::req_i64(row, "row_version")?,
        created_at: ru::ts(row, "created_at").unwrap_or_else(Utc::now),
        updated_at: ru::ts(row, "updated_at").unwrap_or_else(Utc::now),
    })
}

pub async fn insert_item(
    tx: &DatabaseTransaction,
    i: &Item,
    created_command_id: &Uuid,
) -> Result<(), InventoryError> {
    tx.execute(ru::stmt(
        "INSERT INTO inv_items \
         (item_id, entity_id, sku, name, base_uom, stock_policy, \
          inventory_account_id, cogs_account_id, adjustment_account_id, \
          lifecycle, created_command_id, row_version, created_at, updated_at) \
         VALUES ($1::uuid,$2::uuid,$3,$4,$5,$6,$7::uuid,$8::uuid,$9::uuid,$10,$11::uuid,0,NOW(),NOW())",
        vec![
            i.item_id.to_string().into(),
            i.entity_id.to_string().into(),
            i.sku.clone().into(),
            i.name.clone().into(),
            i.base_uom.clone().into(),
            i.stock_policy.as_str().into(),
            i.inventory_account_id.to_string().into(),
            i.cogs_account_id.to_string().into(),
            i.adjustment_account_id.to_string().into(),
            i.lifecycle.as_str().into(),
            created_command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(InventoryError::storage)?;
    Ok(())
}

pub async fn get_item(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    item_id: &Uuid,
) -> Result<Option<Item>, InventoryError> {
    let row = tx
        .query_one(
            ru::stmt(
                &format!("SELECT {ITEM_COLUMNS} FROM inv_items WHERE item_id = $1::uuid AND entity_id = $2::uuid"),
                vec![item_id.to_string().into(), entity_id.to_string().into()],
            ),
        )
        .await
        .map_err(InventoryError::storage)?;
    row.map(|r| decode_item(&r)).transpose()
}

pub async fn get_item_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    item_id: &Uuid,
) -> Result<Option<Item>, InventoryError> {
    let row = tx
        .query_one(
            ru::stmt(
                &format!("SELECT {ITEM_COLUMNS} FROM inv_items WHERE item_id = $1::uuid AND entity_id = $2::uuid FOR UPDATE"),
                vec![item_id.to_string().into(), entity_id.to_string().into()],
            ),
        )
        .await
        .map_err(InventoryError::storage)?;
    row.map(|r| decode_item(&r)).transpose()
}

/// Mutable-facts update (name/accounts/lifecycle) under the item guard —
/// version bumps by exactly 1.
pub async fn update_item(tx: &DatabaseTransaction, i: &Item) -> Result<(), InventoryError> {
    tx.execute(ru::stmt(
        "UPDATE inv_items SET name = $3, inventory_account_id = $4::uuid, \
         cogs_account_id = $5::uuid, adjustment_account_id = $6::uuid, \
         lifecycle = $7, row_version = $8 \
         WHERE item_id = $1::uuid AND entity_id = $2::uuid",
        vec![
            i.item_id.to_string().into(),
            i.entity_id.to_string().into(),
            i.name.clone().into(),
            i.inventory_account_id.to_string().into(),
            i.cogs_account_id.to_string().into(),
            i.adjustment_account_id.to_string().into(),
            i.lifecycle.as_str().into(),
            i.row_version.into(),
        ],
    ))
    .await
    .map_err(InventoryError::storage)?;
    Ok(())
}

pub async fn insert_uom_conversion(
    tx: &DatabaseTransaction,
    item_id: &Uuid,
    uom: &str,
    per_base: &Decimal,
    created_command_id: &Uuid,
) -> Result<(), InventoryError> {
    tx.execute(ru::stmt(
        "INSERT INTO inv_item_uom_conversions (item_id, uom, per_base, created_command_id) \
         VALUES ($1::uuid,$2,$3,$4::uuid)",
        vec![
            item_id.to_string().into(),
            uom.to_string().into(),
            (*per_base).into(),
            created_command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(InventoryError::storage)?;
    Ok(())
}

/// `per_base` for `uom` on `item` — `Some(1)` for the base UOM itself;
/// `None` when no conversion is declared.
pub async fn uom_per_base(
    tx: &DatabaseTransaction,
    item: &Item,
    uom: &str,
) -> Result<Option<Decimal>, InventoryError> {
    if uom == item.base_uom {
        return Ok(Some(Decimal::ONE));
    }
    let row = tx
        .query_one(ru::stmt(
            "SELECT per_base::text AS per_base FROM inv_item_uom_conversions \
                 WHERE item_id = $1::uuid AND uom = $2",
            vec![item.item_id.to_string().into(), uom.to_string().into()],
        ))
        .await
        .map_err(InventoryError::storage)?;
    match row {
        Some(r) => Ok(Some(dec_col(&r, "per_base")?)),
        None => Ok(None),
    }
}

// ===========================================================================
// Warehouses / locations
// ===========================================================================

const WAREHOUSE_COLUMNS: &str = "warehouse_id::text AS warehouse_id, \
     entity_id::text AS entity_id, code, name, lifecycle, \
     row_version::text AS row_version, created_at, updated_at";

fn decode_warehouse(row: &sea_orm::QueryResult) -> Result<Warehouse, InventoryError> {
    Ok(Warehouse {
        warehouse_id: ru::req_uuid(row, "warehouse_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        code: ru::req_str(row, "code")?,
        name: ru::req_str(row, "name")?,
        lifecycle: ResourceLifecycle::parse(&ru::req_str(row, "lifecycle")?)
            .ok_or_else(|| InventoryError::dependency("lifecycle_decode"))?,
        row_version: ru::req_i64(row, "row_version")?,
        created_at: ru::ts(row, "created_at").unwrap_or_else(Utc::now),
        updated_at: ru::ts(row, "updated_at").unwrap_or_else(Utc::now),
    })
}

pub async fn insert_warehouse(
    tx: &DatabaseTransaction,
    w: &Warehouse,
    created_command_id: &Uuid,
) -> Result<(), InventoryError> {
    tx.execute(ru::stmt(
        "INSERT INTO inv_warehouses \
         (warehouse_id, entity_id, code, name, lifecycle, created_command_id, \
          row_version, created_at, updated_at) \
         VALUES ($1::uuid,$2::uuid,$3,$4,$5,$6::uuid,0,NOW(),NOW())",
        vec![
            w.warehouse_id.to_string().into(),
            w.entity_id.to_string().into(),
            w.code.clone().into(),
            w.name.clone().into(),
            w.lifecycle.as_str().into(),
            created_command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(InventoryError::storage)?;
    Ok(())
}

pub async fn get_warehouse(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    warehouse_id: &Uuid,
) -> Result<Option<Warehouse>, InventoryError> {
    get_warehouse_locked(tx, entity_id, warehouse_id, "").await
}

/// The warehouse read every command that places stock or a location in it
/// takes: a shared row lock, so a concurrent deactivation (which takes the
/// row `FOR UPDATE`) waits for it, and it sees `INACTIVE` once that commits.
pub async fn get_warehouse_for_share(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    warehouse_id: &Uuid,
) -> Result<Option<Warehouse>, InventoryError> {
    get_warehouse_locked(tx, entity_id, warehouse_id, " FOR SHARE").await
}

/// The deactivation read: an exclusive row lock on the warehouse.
pub async fn get_warehouse_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    warehouse_id: &Uuid,
) -> Result<Option<Warehouse>, InventoryError> {
    get_warehouse_locked(tx, entity_id, warehouse_id, " FOR UPDATE").await
}

async fn get_warehouse_locked(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    warehouse_id: &Uuid,
    lock: &str,
) -> Result<Option<Warehouse>, InventoryError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {WAREHOUSE_COLUMNS} FROM inv_warehouses \
                          WHERE warehouse_id = $1::uuid AND entity_id = $2::uuid{lock}"
            ),
            vec![
                warehouse_id.to_string().into(),
                entity_id.to_string().into(),
            ],
        ))
        .await
        .map_err(InventoryError::storage)?;
    row.map(|r| decode_warehouse(&r)).transpose()
}

/// Lifecycle update under the warehouse guard (`ACTIVE -> INACTIVE` only,
/// version +1).
pub async fn update_warehouse(
    tx: &DatabaseTransaction,
    w: &Warehouse,
) -> Result<(), InventoryError> {
    tx.execute(ru::stmt(
        "UPDATE inv_warehouses SET lifecycle = $3, row_version = $4 \
         WHERE warehouse_id = $1::uuid AND entity_id = $2::uuid",
        vec![
            w.warehouse_id.to_string().into(),
            w.entity_id.to_string().into(),
            w.lifecycle.as_str().into(),
            w.row_version.into(),
        ],
    ))
    .await
    .map_err(InventoryError::storage)?;
    Ok(())
}

/// Stock quantities on the warehouse (physical, across items and
/// locations) and transfers still in transit from or to it. Deactivation
/// is allowed only when both are zero.
pub async fn warehouse_holdings(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    warehouse_id: &Uuid,
) -> Result<(bool, bool), InventoryError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT EXISTS (SELECT 1 FROM inv_stock_balances \
                             WHERE entity_id = $1::uuid AND warehouse_id = $2::uuid \
                               AND qty_physical <> 0) AS has_stock, \
                    EXISTS (SELECT 1 FROM inv_transfers \
                             WHERE entity_id = $1::uuid AND state = 'IN_TRANSIT' \
                               AND (from_warehouse_id = $2::uuid \
                                    OR to_warehouse_id = $2::uuid)) AS has_transit",
            vec![
                entity_id.to_string().into(),
                warehouse_id.to_string().into(),
            ],
        ))
        .await
        .map_err(InventoryError::storage)?
        .ok_or_else(|| InventoryError::dependency("warehouse_holdings_missing"))?;
    Ok((bool_col(&row, "has_stock")?, bool_col(&row, "has_transit")?))
}

const LOCATION_COLUMNS: &str = "location_id::text AS location_id, \
     entity_id::text AS entity_id, warehouse_id::text AS warehouse_id, \
     code, is_default, lifecycle, row_version::text AS row_version";

fn decode_location(row: &sea_orm::QueryResult) -> Result<Location, InventoryError> {
    Ok(Location {
        location_id: ru::req_uuid(row, "location_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        warehouse_id: ru::req_uuid(row, "warehouse_id")?,
        code: ru::req_str(row, "code")?,
        is_default: bool_col(row, "is_default")?,
        lifecycle: ResourceLifecycle::parse(&ru::req_str(row, "lifecycle")?)
            .ok_or_else(|| InventoryError::dependency("lifecycle_decode"))?,
        row_version: ru::req_i64(row, "row_version")?,
    })
}

pub async fn insert_location(
    tx: &DatabaseTransaction,
    l: &Location,
    created_command_id: &Uuid,
) -> Result<(), InventoryError> {
    tx.execute(ru::stmt(
        "INSERT INTO inv_locations \
         (location_id, entity_id, warehouse_id, code, is_default, lifecycle, \
          created_command_id, row_version) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5,$6,$7::uuid,0)",
        vec![
            l.location_id.to_string().into(),
            l.entity_id.to_string().into(),
            l.warehouse_id.to_string().into(),
            l.code.clone().into(),
            l.is_default.into(),
            l.lifecycle.as_str().into(),
            created_command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(InventoryError::storage)?;
    Ok(())
}

pub async fn get_location(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    location_id: &Uuid,
) -> Result<Option<Location>, InventoryError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {LOCATION_COLUMNS} FROM inv_locations \
                          WHERE location_id = $1::uuid AND entity_id = $2::uuid"
            ),
            vec![location_id.to_string().into(), entity_id.to_string().into()],
        ))
        .await
        .map_err(InventoryError::storage)?;
    row.map(|r| decode_location(&r)).transpose()
}

/// The warehouse's single default location — the grain callers resolve
/// to when a spec names only a warehouse.
pub async fn default_location(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    warehouse_id: &Uuid,
) -> Result<Option<Location>, InventoryError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {LOCATION_COLUMNS} FROM inv_locations \
                          WHERE warehouse_id = $1::uuid AND entity_id = $2::uuid AND is_default"
            ),
            vec![
                warehouse_id.to_string().into(),
                entity_id.to_string().into(),
            ],
        ))
        .await
        .map_err(InventoryError::storage)?;
    row.map(|r| decode_location(&r)).transpose()
}

// ===========================================================================
// Costing policies
// ===========================================================================

const POLICY_COLUMNS: &str = "policy_id::text AS policy_id, entity_id::text AS entity_id, \
     book_id::text AS book_id, method, version::text AS version, is_active, \
     effective_from::text AS effective_from";

fn decode_policy(row: &sea_orm::QueryResult) -> Result<CostingPolicy, InventoryError> {
    Ok(CostingPolicy {
        policy_id: ru::req_uuid(row, "policy_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        book_id: ru::req_uuid(row, "book_id")?,
        method: CostingMethod::parse(&ru::req_str(row, "method")?)
            .ok_or_else(|| InventoryError::dependency("method_decode"))?,
        version: ru::req_str(row, "version")?
            .parse()
            .map_err(|_| InventoryError::dependency("version_decode"))?,
        is_active: bool_col(row, "is_active")?,
        effective_from: parse_date(ru::req_str(row, "effective_from")?, "effective_from")?,
    })
}

pub async fn active_costing_policy(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    book_id: &Uuid,
) -> Result<Option<CostingPolicy>, InventoryError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {POLICY_COLUMNS} FROM inv_costing_policies \
                          WHERE entity_id = $1::uuid AND book_id = $2::uuid AND is_active"
            ),
            vec![entity_id.to_string().into(), book_id.to_string().into()],
        ))
        .await
        .map_err(InventoryError::storage)?;
    row.map(|r| decode_policy(&r)).transpose()
}

/// The latest declared version for (entity, book) — `set` writes
/// `max+1`. `FOR UPDATE` on the parent resource is unnecessary: the
/// unique index serializes concurrent same-version inserts.
pub async fn max_policy_version(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    book_id: &Uuid,
) -> Result<i32, InventoryError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT MAX(version)::text AS v FROM inv_costing_policies \
                 WHERE entity_id = $1::uuid AND book_id = $2::uuid",
            vec![entity_id.to_string().into(), book_id.to_string().into()],
        ))
        .await
        .map_err(InventoryError::storage)?;
    match row {
        Some(r) => Ok(ru::opt_str(&r, "v")?
            .map(|v| v.parse())
            .transpose()
            .map_err(|_| InventoryError::dependency("version_decode"))?
            .unwrap_or(0)),
        None => Ok(0),
    }
}

/// Insert a policy row (the caller has already deactivated prior
/// versions and chosen `version = max+1`). On a same-version collision
/// the row must match exactly — the dedupe anchor for replays.
pub async fn insert_costing_policy(
    tx: &DatabaseTransaction,
    p: &CostingPolicy,
    created_command_id: &Uuid,
) -> Result<(), InventoryError> {
    tx.execute(ru::stmt(
        "INSERT INTO inv_costing_policies \
         (policy_id, entity_id, book_id, method, version, is_active, \
          effective_from, created_command_id) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5,$6,$7::date,$8::uuid)",
        vec![
            p.policy_id.to_string().into(),
            p.entity_id.to_string().into(),
            p.book_id.to_string().into(),
            p.method.as_str().into(),
            p.version.into(),
            p.is_active.into(),
            p.effective_from.to_db_string().into(),
            created_command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(InventoryError::storage)?;
    Ok(())
}

pub async fn deactivate_costing_policies(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    book_id: &Uuid,
) -> Result<(), InventoryError> {
    tx.execute(ru::stmt(
        "UPDATE inv_costing_policies SET is_active = FALSE \
         WHERE entity_id = $1::uuid AND book_id = $2::uuid AND is_active",
        vec![entity_id.to_string().into(), book_id.to_string().into()],
    ))
    .await
    .map_err(InventoryError::storage)?;
    Ok(())
}

// ===========================================================================
// Source documents
// ===========================================================================

const SOURCE_DOC_COLUMNS: &str = "source_document_id::text AS source_document_id, \
     entity_id::text AS entity_id, kind, external_ref, \
     party_id::text AS party_id, header_id::text AS header_id, \
     lifecycle, row_version::text AS row_version";

fn decode_source_document(row: &sea_orm::QueryResult) -> Result<SourceDocument, InventoryError> {
    Ok(SourceDocument {
        source_document_id: ru::req_uuid(row, "source_document_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        kind: SourceDocumentKind::parse(&ru::req_str(row, "kind")?)
            .ok_or_else(|| InventoryError::dependency("kind_decode"))?,
        external_ref: ru::opt_str(row, "external_ref")?,
        party_id: ru::opt_uuid(row, "party_id")?,
        header_id: ru::opt_uuid(row, "header_id")?,
        lifecycle: SourceDocumentLifecycle::parse(&ru::req_str(row, "lifecycle")?)
            .ok_or_else(|| InventoryError::dependency("lifecycle_decode"))?,
        row_version: ru::req_i64(row, "row_version")?,
    })
}

pub async fn insert_source_document(
    tx: &DatabaseTransaction,
    d: &SourceDocument,
    created_command_id: &Uuid,
) -> Result<(), InventoryError> {
    tx.execute(ru::stmt(
        "INSERT INTO inv_source_documents \
         (source_document_id, entity_id, kind, external_ref, party_id, header_id, \
          lifecycle, created_command_id, row_version) \
         VALUES ($1::uuid,$2::uuid,$3,$4,$5::uuid,$6::uuid,$7,$8::uuid,0)",
        vec![
            d.source_document_id.to_string().into(),
            d.entity_id.to_string().into(),
            d.kind.as_str().into(),
            d.external_ref.clone().into(),
            d.party_id.map(|u| u.to_string()).into(),
            d.header_id.map(|u| u.to_string()).into(),
            d.lifecycle.as_str().into(),
            created_command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(InventoryError::storage)?;
    Ok(())
}

pub async fn get_source_document(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    source_document_id: &Uuid,
) -> Result<Option<SourceDocument>, InventoryError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {SOURCE_DOC_COLUMNS} FROM inv_source_documents \
                          WHERE source_document_id = $1::uuid AND entity_id = $2::uuid"
            ),
            vec![
                source_document_id.to_string().into(),
                entity_id.to_string().into(),
            ],
        ))
        .await
        .map_err(InventoryError::storage)?;
    row.map(|r| decode_source_document(&r)).transpose()
}

pub async fn insert_source_line(
    tx: &DatabaseTransaction,
    l: &SourceDocumentLine,
    created_command_id: &Uuid,
) -> Result<(), InventoryError> {
    tx.execute(ru::stmt(
        "INSERT INTO inv_source_document_lines \
         (source_line_id, entity_id, source_document_id, ordinal, item_id, \
          qty, uom, unit_cost, created_command_id) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5::uuid,$6,$7,$8,$9::uuid)",
        vec![
            l.source_line_id.to_string().into(),
            l.entity_id.to_string().into(),
            l.source_document_id.to_string().into(),
            l.ordinal.into(),
            l.item_id.to_string().into(),
            l.qty.into(),
            l.uom.clone().into(),
            l.unit_cost.into(),
            created_command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(InventoryError::storage)?;
    Ok(())
}

const SOURCE_LINE_COLUMNS: &str = "source_line_id::text AS source_line_id, \
     entity_id::text AS entity_id, source_document_id::text AS source_document_id, \
     ordinal::text AS ordinal, item_id::text AS item_id, qty::text AS qty, \
     uom, unit_cost::text AS unit_cost";

fn decode_source_line(row: &sea_orm::QueryResult) -> Result<SourceDocumentLine, InventoryError> {
    Ok(SourceDocumentLine {
        source_line_id: ru::req_uuid(row, "source_line_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        source_document_id: ru::req_uuid(row, "source_document_id")?,
        ordinal: ru::req_str(row, "ordinal")?
            .parse()
            .map_err(|_| InventoryError::dependency("ordinal_decode"))?,
        item_id: ru::req_uuid(row, "item_id")?,
        qty: dec_col(row, "qty")?,
        uom: ru::req_str(row, "uom")?,
        unit_cost: opt_dec_col(row, "unit_cost")?,
    })
}

pub async fn get_source_line(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    source_line_id: &Uuid,
) -> Result<Option<SourceDocumentLine>, InventoryError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {SOURCE_LINE_COLUMNS} FROM inv_source_document_lines \
                          WHERE source_line_id = $1::uuid AND entity_id = $2::uuid"
            ),
            vec![
                source_line_id.to_string().into(),
                entity_id.to_string().into(),
            ],
        ))
        .await
        .map_err(InventoryError::storage)?;
    row.map(|r| decode_source_line(&r)).transpose()
}

pub async fn list_source_lines(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    source_document_id: &Uuid,
) -> Result<Vec<SourceDocumentLine>, InventoryError> {
    let rows = tx
        .query_all(ru::stmt(
            &format!(
                "SELECT {SOURCE_LINE_COLUMNS} FROM inv_source_document_lines \
                          WHERE entity_id = $1::uuid AND source_document_id = $2::uuid \
                          ORDER BY ordinal"
            ),
            vec![
                entity_id.to_string().into(),
                source_document_id.to_string().into(),
            ],
        ))
        .await
        .map_err(InventoryError::storage)?;
    rows.iter().map(decode_source_line).collect()
}

// ===========================================================================
// Stock balances — the lockable stock resource
// ===========================================================================

const BALANCE_COLUMNS: &str = "entity_id::text AS entity_id, item_id::text AS item_id, \
     warehouse_id::text AS warehouse_id, location_id::text AS location_id, \
     qty_physical::text AS qty_physical, qty_reserved::text AS qty_reserved, \
     value::text AS value, unit_cost::text AS unit_cost, \
     last_movement_seq::text AS last_movement_seq, row_version::text AS row_version";

fn decode_balance(row: &sea_orm::QueryResult) -> Result<StockBalance, InventoryError> {
    Ok(StockBalance {
        entity_id: ru::req_uuid(row, "entity_id")?,
        item_id: ru::req_uuid(row, "item_id")?,
        warehouse_id: ru::req_uuid(row, "warehouse_id")?,
        location_id: ru::req_uuid(row, "location_id")?,
        qty_physical: dec_col(row, "qty_physical")?,
        qty_reserved: dec_col(row, "qty_reserved")?,
        value: dec_col(row, "value")?,
        unit_cost: dec_col(row, "unit_cost")?,
        last_movement_seq: ru::req_i64(row, "last_movement_seq")?,
        row_version: ru::req_i64(row, "row_version")?,
    })
}

/// Create the balance row if absent (zero stock) — the resource appears
/// lazily on the first movement to touch it. `ON CONFLICT DO NOTHING`
/// keeps racing first-movements from erroring; the follow-up `FOR
/// UPDATE` read then linearizes them on the winner's row.
pub async fn ensure_balance(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    item_id: &Uuid,
    warehouse_id: &Uuid,
    location_id: &Uuid,
) -> Result<(), InventoryError> {
    tx.execute(ru::stmt(
        "INSERT INTO inv_stock_balances \
         (entity_id, item_id, warehouse_id, location_id) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid) \
         ON CONFLICT (entity_id, item_id, warehouse_id, location_id) DO NOTHING",
        vec![
            entity_id.to_string().into(),
            item_id.to_string().into(),
            warehouse_id.to_string().into(),
            location_id.to_string().into(),
        ],
    ))
    .await
    .map_err(InventoryError::storage)?;
    Ok(())
}

/// `FOR UPDATE` read — the stock-tier lock in the lock-order contract.
/// Callers `ensure_balance` first so the row exists to lock.
pub async fn get_balance_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    item_id: &Uuid,
    warehouse_id: &Uuid,
    location_id: &Uuid,
) -> Result<StockBalance, InventoryError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {BALANCE_COLUMNS} FROM inv_stock_balances \
                          WHERE entity_id = $1::uuid AND item_id = $2::uuid \
                          AND warehouse_id = $3::uuid AND location_id = $4::uuid \
                          FOR UPDATE"
            ),
            vec![
                entity_id.to_string().into(),
                item_id.to_string().into(),
                warehouse_id.to_string().into(),
                location_id.to_string().into(),
            ],
        ))
        .await
        .map_err(InventoryError::storage)?;
    let row = row.ok_or_else(|| {
        InventoryError::dependency(format!(
            "balance_missing_after_ensure:{item_id}:{warehouse_id}"
        ))
    })?;
    decode_balance(&row)
}

/// Plain (unlocked) read for the read surface.
pub async fn get_balance(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    item_id: &Uuid,
    warehouse_id: &Uuid,
    location_id: &Uuid,
) -> Result<Option<StockBalance>, InventoryError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {BALANCE_COLUMNS} FROM inv_stock_balances \
                          WHERE entity_id = $1::uuid AND item_id = $2::uuid \
                          AND warehouse_id = $3::uuid AND location_id = $4::uuid"
            ),
            vec![
                entity_id.to_string().into(),
                item_id.to_string().into(),
                warehouse_id.to_string().into(),
                location_id.to_string().into(),
            ],
        ))
        .await
        .map_err(InventoryError::storage)?;
    row.map(|r| decode_balance(&r)).transpose()
}

/// Persist the post-fold balance — `last_movement_seq` and `row_version`
/// each advance by exactly 1 under the balance guard.
pub async fn update_balance(
    tx: &DatabaseTransaction,
    b: &StockBalance,
) -> Result<(), InventoryError> {
    tx.execute(ru::stmt(
        "UPDATE inv_stock_balances SET qty_physical = $5, qty_reserved = $6, \
         value = $7, unit_cost = $8, last_movement_seq = $9, row_version = $10 \
         WHERE entity_id = $1::uuid AND item_id = $2::uuid \
         AND warehouse_id = $3::uuid AND location_id = $4::uuid",
        vec![
            b.entity_id.to_string().into(),
            b.item_id.to_string().into(),
            b.warehouse_id.to_string().into(),
            b.location_id.to_string().into(),
            b.qty_physical.into(),
            b.qty_reserved.into(),
            b.value.into(),
            b.unit_cost.into(),
            b.last_movement_seq.into(),
            b.row_version.into(),
        ],
    ))
    .await
    .map_err(InventoryError::storage)?;
    Ok(())
}

pub async fn list_balances(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    item_id: Option<&Uuid>,
    warehouse_id: Option<&Uuid>,
    limit: i64,
) -> Result<Vec<StockBalance>, InventoryError> {
    let rows = tx
        .query_all(ru::stmt(
            &format!(
                "SELECT {BALANCE_COLUMNS} FROM inv_stock_balances \
                          WHERE entity_id = $1::uuid \
                          AND ($2::uuid IS NULL OR item_id = $2::uuid) \
                          AND ($3::uuid IS NULL OR warehouse_id = $3::uuid) \
                          ORDER BY item_id, warehouse_id, location_id LIMIT $4"
            ),
            vec![
                entity_id.to_string().into(),
                item_id.map(|u| u.to_string()).into(),
                warehouse_id.map(|u| u.to_string()).into(),
                limit.into(),
            ],
        ))
        .await
        .map_err(InventoryError::storage)?;
    rows.iter().map(decode_balance).collect()
}

// ===========================================================================
// Movements + valuation layers
// ===========================================================================

pub async fn insert_movement(
    tx: &DatabaseTransaction,
    m: &StockMovement,
) -> Result<(), InventoryError> {
    tx.execute(ru::stmt(
        "INSERT INTO inv_stock_movements \
         (movement_id, entity_id, item_id, warehouse_id, location_id, seq, \
          kind, adjustment_kind, qty_delta, value_delta, unit_cost, \
          qty_after, value_after, accounting_date, book_id, journal_id, \
          reservation_id, transfer_id, source_movement_id, \
          source_document_id, source_line_id, costing_policy_id, command_id) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid,$5::uuid,$6,$7,$8,$9,$10,$11, \
                 $12,$13,$14::date,$15::uuid,$16::uuid,$17::uuid,$18::uuid,$19::uuid, \
                 $20::uuid,$21::uuid,$22::uuid,$23::uuid)",
        vec![
            m.movement_id.to_string().into(),
            m.entity_id.to_string().into(),
            m.item_id.to_string().into(),
            m.warehouse_id.to_string().into(),
            m.location_id.to_string().into(),
            m.seq.into(),
            m.kind.as_str().into(),
            m.adjustment_kind.map(|k| k.as_str()).into(),
            m.qty_delta.into(),
            m.value_delta.into(),
            m.unit_cost.into(),
            m.qty_after.into(),
            m.value_after.into(),
            m.accounting_date.to_db_string().into(),
            m.book_id.map(|u| u.to_string()).into(),
            m.journal_id.map(|u| u.to_string()).into(),
            m.reservation_id.map(|u| u.to_string()).into(),
            m.transfer_id.map(|u| u.to_string()).into(),
            m.source_movement_id.map(|u| u.to_string()).into(),
            m.source_document_id.map(|u| u.to_string()).into(),
            m.source_line_id.map(|u| u.to_string()).into(),
            m.costing_policy_id.to_string().into(),
            m.command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(InventoryError::storage)?;
    Ok(())
}

pub async fn insert_layer(
    tx: &DatabaseTransaction,
    layer_id: &Uuid,
    m: &StockMovement,
) -> Result<(), InventoryError> {
    tx.execute(ru::stmt(
        "INSERT INTO inv_valuation_layers \
         (layer_id, entity_id, item_id, warehouse_id, location_id, movement_id, \
          seq, costing_policy_id, qty_on_hand, value_on_hand, unit_cost) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid,$5::uuid,$6::uuid,$7,$8::uuid,$9,$10,$11)",
        vec![
            layer_id.to_string().into(),
            m.entity_id.to_string().into(),
            m.item_id.to_string().into(),
            m.warehouse_id.to_string().into(),
            m.location_id.to_string().into(),
            m.movement_id.to_string().into(),
            m.seq.into(),
            m.costing_policy_id.to_string().into(),
            m.qty_after.into(),
            m.value_after.into(),
            m.unit_cost.into(),
        ],
    ))
    .await
    .map_err(InventoryError::storage)?;
    Ok(())
}

/// The backdate-freeze threshold: the latest `accounting_date` among the
/// priced-outbound kinds (ISSUE / RETURN_ISSUE / TRANSFER_OUT /
/// VENDOR_RETURN) already
/// folded on this balance resource. A movement dated strictly before it
/// would retro-change their cost basis — the lane rejects instead of
/// silently mutating posted COGS.
pub async fn latest_priced_outbound_date(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    item_id: &Uuid,
    warehouse_id: &Uuid,
    location_id: &Uuid,
) -> Result<Option<AccountingDate>, InventoryError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT MAX(accounting_date)::text AS d FROM inv_stock_movements \
                 WHERE entity_id = $1::uuid AND item_id = $2::uuid \
                 AND warehouse_id = $3::uuid AND location_id = $4::uuid \
                 AND kind IN ('ISSUE','RETURN_ISSUE','TRANSFER_OUT','VENDOR_RETURN')",
            vec![
                entity_id.to_string().into(),
                item_id.to_string().into(),
                warehouse_id.to_string().into(),
                location_id.to_string().into(),
            ],
        ))
        .await
        .map_err(InventoryError::storage)?;
    match row {
        Some(r) => ru::opt_str(&r, "d")?
            .map(|v| parse_date(v, "accounting_date"))
            .transpose(),
        None => Ok(None),
    }
}

const MOVEMENT_COLUMNS: &str = "movement_id::text AS movement_id, \
     entity_id::text AS entity_id, item_id::text AS item_id, \
     warehouse_id::text AS warehouse_id, location_id::text AS location_id, \
     seq::text AS seq, kind, adjustment_kind, \
     qty_delta::text AS qty_delta, value_delta::text AS value_delta, \
     unit_cost::text AS unit_cost, qty_after::text AS qty_after, \
     value_after::text AS value_after, accounting_date::text AS accounting_date, \
     book_id::text AS book_id, journal_id::text AS journal_id, \
     reservation_id::text AS reservation_id, transfer_id::text AS transfer_id, \
     source_movement_id::text AS source_movement_id, \
     source_document_id::text AS source_document_id, \
     source_line_id::text AS source_line_id, \
     costing_policy_id::text AS costing_policy_id, \
     command_id::text AS command_id, created_at";

fn decode_movement(row: &sea_orm::QueryResult) -> Result<StockMovement, InventoryError> {
    Ok(StockMovement {
        movement_id: ru::req_uuid(row, "movement_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        item_id: ru::req_uuid(row, "item_id")?,
        warehouse_id: ru::req_uuid(row, "warehouse_id")?,
        location_id: ru::req_uuid(row, "location_id")?,
        seq: ru::req_i64(row, "seq")?,
        kind: MovementKind::parse(&ru::req_str(row, "kind")?)
            .ok_or_else(|| InventoryError::dependency("kind_decode"))?,
        adjustment_kind: ru::opt_str(row, "adjustment_kind")?
            .map(|s| AdjustmentKind::parse(&s))
            .and_then(|o| o),
        qty_delta: dec_col(row, "qty_delta")?,
        value_delta: dec_col(row, "value_delta")?,
        unit_cost: dec_col(row, "unit_cost")?,
        qty_after: dec_col(row, "qty_after")?,
        value_after: dec_col(row, "value_after")?,
        accounting_date: parse_date(ru::req_str(row, "accounting_date")?, "accounting_date")?,
        book_id: ru::opt_uuid(row, "book_id")?,
        journal_id: ru::opt_uuid(row, "journal_id")?,
        reservation_id: ru::opt_uuid(row, "reservation_id")?,
        transfer_id: ru::opt_uuid(row, "transfer_id")?,
        source_movement_id: ru::opt_uuid(row, "source_movement_id")?,
        source_document_id: ru::opt_uuid(row, "source_document_id")?,
        source_line_id: ru::opt_uuid(row, "source_line_id")?,
        costing_policy_id: ru::req_uuid(row, "costing_policy_id")?,
        command_id: ru::req_uuid(row, "command_id")?,
        created_at: ru::ts(row, "created_at").unwrap_or_else(Utc::now),
    })
}

pub async fn get_movement(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    movement_id: &Uuid,
) -> Result<Option<StockMovement>, InventoryError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {MOVEMENT_COLUMNS} FROM inv_stock_movements \
                          WHERE movement_id = $1::uuid AND entity_id = $2::uuid"
            ),
            vec![movement_id.to_string().into(), entity_id.to_string().into()],
        ))
        .await
        .map_err(InventoryError::storage)?;
    row.map(|r| decode_movement(&r)).transpose()
}

pub async fn list_movements(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    item_id: &Uuid,
    warehouse_id: Option<&Uuid>,
    limit: i64,
) -> Result<Vec<StockMovement>, InventoryError> {
    let rows = tx
        .query_all(ru::stmt(
            &format!(
                "SELECT {MOVEMENT_COLUMNS} FROM inv_stock_movements \
                          WHERE entity_id = $1::uuid AND item_id = $2::uuid \
                          AND ($3::uuid IS NULL OR warehouse_id = $3::uuid) \
                          ORDER BY warehouse_id, location_id, seq LIMIT $4"
            ),
            vec![
                entity_id.to_string().into(),
                item_id.to_string().into(),
                warehouse_id.map(|u| u.to_string()).into(),
                limit.into(),
            ],
        ))
        .await
        .map_err(InventoryError::storage)?;
    rows.iter().map(decode_movement).collect()
}

// ===========================================================================
// Reservations
// ===========================================================================

const RESERVATION_COLUMNS: &str = "reservation_id::text AS reservation_id, \
     entity_id::text AS entity_id, item_id::text AS item_id, \
     warehouse_id::text AS warehouse_id, location_id::text AS location_id, \
     source_document_id::text AS source_document_id, \
     qty_initial::text AS qty_initial, qty_outstanding::text AS qty_outstanding, \
     state, expires_on::text AS expires_on, \
     row_version::text AS row_version, created_at, updated_at";

fn decode_reservation(row: &sea_orm::QueryResult) -> Result<Reservation, InventoryError> {
    Ok(Reservation {
        reservation_id: ru::req_uuid(row, "reservation_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        item_id: ru::req_uuid(row, "item_id")?,
        warehouse_id: ru::req_uuid(row, "warehouse_id")?,
        location_id: ru::req_uuid(row, "location_id")?,
        source_document_id: ru::opt_uuid(row, "source_document_id")?,
        qty_initial: dec_col(row, "qty_initial")?,
        qty_outstanding: dec_col(row, "qty_outstanding")?,
        state: ReservationState::parse(&ru::req_str(row, "state")?)
            .ok_or_else(|| InventoryError::dependency("state_decode"))?,
        expires_on: ru::opt_str(row, "expires_on")?
            .map(|v| parse_date(v, "expires_on"))
            .transpose()?,
        row_version: ru::req_i64(row, "row_version")?,
        created_at: ru::ts(row, "created_at").unwrap_or_else(Utc::now),
        updated_at: ru::ts(row, "updated_at").unwrap_or_else(Utc::now),
    })
}

pub async fn insert_reservation(
    tx: &DatabaseTransaction,
    r: &Reservation,
    created_command_id: &Uuid,
) -> Result<(), InventoryError> {
    tx.execute(ru::stmt(
        "INSERT INTO inv_reservations \
         (reservation_id, entity_id, item_id, warehouse_id, location_id, \
          source_document_id, qty_initial, qty_outstanding, state, expires_on, \
          created_command_id, closed_command_id, row_version) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid,$5::uuid,$6::uuid,$7,$8,$9,$10::date,$11::uuid,NULL,0)",
        vec![
            r.reservation_id.to_string().into(),
            r.entity_id.to_string().into(),
            r.item_id.to_string().into(),
            r.warehouse_id.to_string().into(),
            r.location_id.to_string().into(),
            r.source_document_id.map(|u| u.to_string()).into(),
            r.qty_initial.into(),
            r.qty_outstanding.into(),
            r.state.as_str().into(),
            r.expires_on.map(|d| d.to_db_string()).into(),
            created_command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(InventoryError::storage)?;
    Ok(())
}

pub async fn get_reservation(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    reservation_id: &Uuid,
) -> Result<Option<Reservation>, InventoryError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {RESERVATION_COLUMNS} FROM inv_reservations \
                          WHERE reservation_id = $1::uuid AND entity_id = $2::uuid"
            ),
            vec![
                reservation_id.to_string().into(),
                entity_id.to_string().into(),
            ],
        ))
        .await
        .map_err(InventoryError::storage)?;
    row.map(|r| decode_reservation(&r)).transpose()
}

pub async fn get_reservation_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    reservation_id: &Uuid,
) -> Result<Option<Reservation>, InventoryError> {
    super::lock_trace::note(super::lock_trace::LockEvent::Reservation {
        id: *reservation_id,
    });
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {RESERVATION_COLUMNS} FROM inv_reservations \
                          WHERE reservation_id = $1::uuid AND entity_id = $2::uuid FOR UPDATE"
            ),
            vec![
                reservation_id.to_string().into(),
                entity_id.to_string().into(),
            ],
        ))
        .await
        .map_err(InventoryError::storage)?;
    row.map(|r| decode_reservation(&r)).transpose()
}

/// Persist the post-event reservation — `qty_outstanding` may only
/// decrease; terminal transitions stamp `closed_command_id`.
pub async fn update_reservation(
    tx: &DatabaseTransaction,
    r: &Reservation,
    closed_command_id: Option<&Uuid>,
) -> Result<(), InventoryError> {
    tx.execute(ru::stmt(
        "UPDATE inv_reservations SET qty_outstanding = $3, state = $4, \
         closed_command_id = $5::uuid, row_version = $6 \
         WHERE reservation_id = $1::uuid AND entity_id = $2::uuid",
        vec![
            r.reservation_id.to_string().into(),
            r.entity_id.to_string().into(),
            r.qty_outstanding.into(),
            r.state.as_str().into(),
            closed_command_id.map(|u| u.to_string()).into(),
            r.row_version.into(),
        ],
    ))
    .await
    .map_err(InventoryError::storage)?;
    Ok(())
}

pub async fn insert_reservation_event(
    tx: &DatabaseTransaction,
    reservation_event_id: &Uuid,
    entity_id: &Uuid,
    reservation_id: &Uuid,
    kind: ReservationEventKind,
    qty: &Decimal,
    command_id: &Uuid,
) -> Result<(), InventoryError> {
    tx.execute(ru::stmt(
        "INSERT INTO inv_reservation_events \
         (reservation_event_id, entity_id, reservation_id, kind, qty, command_id) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5,$6::uuid)",
        vec![
            reservation_event_id.to_string().into(),
            entity_id.to_string().into(),
            reservation_id.to_string().into(),
            kind.as_str().into(),
            (*qty).into(),
            command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(InventoryError::storage)?;
    Ok(())
}

pub async fn list_reservations(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    item_id: Option<&Uuid>,
    warehouse_id: Option<&Uuid>,
    state: Option<ReservationState>,
    limit: i64,
) -> Result<Vec<Reservation>, InventoryError> {
    let rows = tx
        .query_all(ru::stmt(
            &format!(
                "SELECT {RESERVATION_COLUMNS} FROM inv_reservations \
                          WHERE entity_id = $1::uuid \
                          AND ($2::uuid IS NULL OR item_id = $2::uuid) \
                          AND ($3::uuid IS NULL OR warehouse_id = $3::uuid) \
                          AND ($4 IS NULL OR state = $4) \
                          ORDER BY created_at, reservation_id LIMIT $5"
            ),
            vec![
                entity_id.to_string().into(),
                item_id.map(|u| u.to_string()).into(),
                warehouse_id.map(|u| u.to_string()).into(),
                state.map(|s| s.as_str()).into(),
                limit.into(),
            ],
        ))
        .await
        .map_err(InventoryError::storage)?;
    rows.iter().map(decode_reservation).collect()
}

// ===========================================================================
// Transfers
// ===========================================================================

const TRANSFER_COLUMNS: &str = "transfer_id::text AS transfer_id, \
     entity_id::text AS entity_id, item_id::text AS item_id, \
     from_warehouse_id::text AS from_warehouse_id, \
     from_location_id::text AS from_location_id, \
     to_warehouse_id::text AS to_warehouse_id, \
     to_location_id::text AS to_location_id, \
     source_document_id::text AS source_document_id, \
     qty_shipped::text AS qty_shipped, qty_received::text AS qty_received, \
     qty_returned::text AS qty_returned, \
     value_shipped::text AS value_shipped, value_received::text AS value_received, \
     unit_cost::text AS unit_cost, costing_policy_id::text AS costing_policy_id, \
     state, dispatch_date::text AS dispatch_date, row_version::text AS row_version";

fn decode_transfer(row: &sea_orm::QueryResult) -> Result<Transfer, InventoryError> {
    Ok(Transfer {
        transfer_id: ru::req_uuid(row, "transfer_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        item_id: ru::req_uuid(row, "item_id")?,
        from_warehouse_id: ru::req_uuid(row, "from_warehouse_id")?,
        from_location_id: ru::req_uuid(row, "from_location_id")?,
        to_warehouse_id: ru::req_uuid(row, "to_warehouse_id")?,
        to_location_id: ru::req_uuid(row, "to_location_id")?,
        source_document_id: ru::opt_uuid(row, "source_document_id")?,
        qty_shipped: dec_col(row, "qty_shipped")?,
        qty_received: dec_col(row, "qty_received")?,
        qty_returned: dec_col(row, "qty_returned")?,
        value_shipped: dec_col(row, "value_shipped")?,
        value_received: dec_col(row, "value_received")?,
        unit_cost: dec_col(row, "unit_cost")?,
        costing_policy_id: ru::req_uuid(row, "costing_policy_id")?,
        state: TransferState::parse(&ru::req_str(row, "state")?)
            .ok_or_else(|| InventoryError::dependency("state_decode"))?,
        dispatch_date: parse_date(ru::req_str(row, "dispatch_date")?, "dispatch_date")?,
        row_version: ru::req_i64(row, "row_version")?,
    })
}

pub async fn insert_transfer(
    tx: &DatabaseTransaction,
    t: &Transfer,
    dispatch_command_id: &Uuid,
    dispatch_movement_id: &Uuid,
) -> Result<(), InventoryError> {
    tx.execute(ru::stmt(
        "INSERT INTO inv_transfers \
         (transfer_id, entity_id, item_id, from_warehouse_id, from_location_id, \
          to_warehouse_id, to_location_id, source_document_id, \
          qty_shipped, qty_received, qty_returned, value_shipped, value_received, \
          unit_cost, costing_policy_id, state, dispatch_command_id, dispatch_movement_id, \
          dispatch_date, row_version) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid,$5::uuid,$6::uuid,$7::uuid,$8::uuid, \
                 $9,0,0,$10,0,$11,$12::uuid,$13,$14::uuid,$15::uuid,$16::date,0)",
        vec![
            t.transfer_id.to_string().into(),
            t.entity_id.to_string().into(),
            t.item_id.to_string().into(),
            t.from_warehouse_id.to_string().into(),
            t.from_location_id.to_string().into(),
            t.to_warehouse_id.to_string().into(),
            t.to_location_id.to_string().into(),
            t.source_document_id.map(|u| u.to_string()).into(),
            t.qty_shipped.into(),
            t.value_shipped.into(),
            t.unit_cost.into(),
            t.costing_policy_id.to_string().into(),
            t.state.as_str().into(),
            dispatch_command_id.to_string().into(),
            dispatch_movement_id.to_string().into(),
            t.dispatch_date.to_db_string().into(),
        ],
    ))
    .await
    .map_err(InventoryError::storage)?;
    Ok(())
}

pub async fn get_transfer(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    transfer_id: &Uuid,
) -> Result<Option<Transfer>, InventoryError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {TRANSFER_COLUMNS} FROM inv_transfers \
                          WHERE transfer_id = $1::uuid AND entity_id = $2::uuid"
            ),
            vec![transfer_id.to_string().into(), entity_id.to_string().into()],
        ))
        .await
        .map_err(InventoryError::storage)?;
    row.map(|r| decode_transfer(&r)).transpose()
}

pub async fn get_transfer_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    transfer_id: &Uuid,
) -> Result<Option<Transfer>, InventoryError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {TRANSFER_COLUMNS} FROM inv_transfers \
                          WHERE transfer_id = $1::uuid AND entity_id = $2::uuid FOR UPDATE"
            ),
            vec![transfer_id.to_string().into(), entity_id.to_string().into()],
        ))
        .await
        .map_err(InventoryError::storage)?;
    row.map(|r| decode_transfer(&r)).transpose()
}

/// Persist the post-leg transfer — receive/return counters and the
/// lifecycle edge under the transfer guard.
pub async fn update_transfer(tx: &DatabaseTransaction, t: &Transfer) -> Result<(), InventoryError> {
    tx.execute(ru::stmt(
        "UPDATE inv_transfers SET qty_received = $3, qty_returned = $4, \
         value_received = $5, state = $6, row_version = $7 \
         WHERE transfer_id = $1::uuid AND entity_id = $2::uuid",
        vec![
            t.transfer_id.to_string().into(),
            t.entity_id.to_string().into(),
            t.qty_received.into(),
            t.qty_returned.into(),
            t.value_received.into(),
            t.state.as_str().into(),
            t.row_version.into(),
        ],
    ))
    .await
    .map_err(InventoryError::storage)?;
    Ok(())
}

pub async fn list_transfers(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    item_id: Option<&Uuid>,
    state: Option<TransferState>,
    limit: i64,
) -> Result<Vec<Transfer>, InventoryError> {
    let rows = tx
        .query_all(ru::stmt(
            &format!(
                "SELECT {TRANSFER_COLUMNS} FROM inv_transfers \
                          WHERE entity_id = $1::uuid \
                          AND ($2::uuid IS NULL OR item_id = $2::uuid) \
                          AND ($3 IS NULL OR state = $3) \
                          ORDER BY created_at, transfer_id LIMIT $4"
            ),
            vec![
                entity_id.to_string().into(),
                item_id.map(|u| u.to_string()).into(),
                state.map(|s| s.as_str()).into(),
                limit.into(),
            ],
        ))
        .await
        .map_err(InventoryError::storage)?;
    rows.iter().map(decode_transfer).collect()
}

// ===========================================================================
// Ledger lookups (no writes — the journal goes through the posting
// bridge; these resolve accounts for plan construction)
// ===========================================================================

/// `chart_of_accounts.account_number` for an id — the plan speaks in
/// account numbers (the bridge re-resolves them into ids).
pub async fn account_number_of(
    tx: &DatabaseTransaction,
    account_id: &Uuid,
) -> Result<Option<String>, InventoryError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT account_number FROM chart_of_accounts WHERE id = $1::uuid",
            vec![account_id.to_string().into()],
        ))
        .await
        .map_err(InventoryError::storage)?;
    match row {
        Some(r) => Ok(Some(ru::req_str(&r, "account_number")?)),
        None => Ok(None),
    }
}
