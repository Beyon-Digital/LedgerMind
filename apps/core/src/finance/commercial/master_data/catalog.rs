//! Catalog — units of measure, catalog items and prices (§10.1 minimum
//! models). Quantities/prices stay `NUMERIC(28,8)` decimal text end to
//! end (contracts/v1/precision-and-rounding.md — s8 never floats).

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::digest;
use super::error::MasterDataError;
use super::rowutil;
use super::types::{
    CatalogItem, CatalogItemKind, CatalogItemSpec, CatalogItemStatus, Price, PriceInput,
    UomDimension, UomInput,
};
use crate::finance::commands::uow::Invocation;

/// One row of `units_of_measure`.
#[derive(Debug, Clone, PartialEq)]
pub struct UnitOfMeasure {
    pub entity_id: Uuid,
    pub uom_code: String,
    pub label: String,
    pub dimension: UomDimension,
    /// s8 decimal text — ratio against the dimension's base unit.
    pub base_ratio: String,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub row_version: i64,
}

fn item_from_row(row: sea_orm::QueryResult) -> Result<CatalogItem, MasterDataError> {
    Ok(CatalogItem {
        catalog_item_id: rowutil::req_uuid(
            rowutil::opt_str(&row, "catalog_item_id")?,
            "catalog_item_id",
        )?,
        entity_id: rowutil::req_uuid(rowutil::opt_str(&row, "entity_id")?, "entity_id")?,
        sku: rowutil::req_str(&row, "sku")?,
        label: rowutil::req_str(&row, "label")?,
        description: rowutil::req_str(&row, "description")?,
        item_kind: CatalogItemKind::parse(&rowutil::req_str(&row, "item_kind")?)
            .ok_or_else(|| MasterDataError::dependency("item_kind_decode"))?,
        uom_code: rowutil::opt_str(&row, "uom_code")?,
        status: CatalogItemStatus::parse(&rowutil::req_str(&row, "status")?)
            .ok_or_else(|| MasterDataError::dependency("item_status_decode"))?,
        created_at: rowutil::ts(&row, "created_at")
            .ok_or_else(|| MasterDataError::dependency("created_at_missing"))?,
        updated_at: rowutil::ts(&row, "updated_at")
            .ok_or_else(|| MasterDataError::dependency("updated_at_missing"))?,
        row_version: rowutil::req_i64(&row, "row_version")?,
    })
}

const ITEM_SELECT: &str =
    "SELECT catalog_item_id::text, entity_id::text, sku, label, description, item_kind, \
     uom_code, status, created_at, updated_at, row_version::text FROM catalog_items";

/// Fetch a catalog item by (entity, sku) — the business key.
pub async fn get_item(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    sku: &str,
) -> Result<Option<CatalogItem>, MasterDataError> {
    tx.query_one(rowutil::stmt(
        &format!("{ITEM_SELECT} WHERE entity_id = $1::uuid AND sku = $2"),
        vec![entity_id.to_string().into(), sku.into()],
    ))
    .await?
    .map(item_from_row)
    .transpose()
}

/// Fetch a catalog item by id.
pub async fn get_item_by_id(
    tx: &DatabaseTransaction,
    catalog_item_id: Uuid,
) -> Result<Option<CatalogItem>, MasterDataError> {
    tx.query_one(rowutil::stmt(
        &format!("{ITEM_SELECT} WHERE catalog_item_id = $1::uuid"),
        vec![catalog_item_id.to_string().into()],
    ))
    .await?
    .map(item_from_row)
    .transpose()
}

/// Fetch a unit of measure.
pub async fn get_uom(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    uom_code: &str,
) -> Result<Option<UnitOfMeasure>, MasterDataError> {
    tx.query_one(rowutil::stmt(
        "SELECT entity_id::text, uom_code, label, dimension, base_ratio::text, \
         created_at, row_version::text FROM units_of_measure \
         WHERE entity_id = $1::uuid AND uom_code = $2",
        vec![entity_id.to_string().into(), uom_code.into()],
    ))
    .await?
    .map(|r| {
        Ok(UnitOfMeasure {
            entity_id: rowutil::req_uuid(rowutil::opt_str(&r, "entity_id")?, "entity_id")?,
            uom_code: rowutil::req_str(&r, "uom_code")?,
            label: rowutil::req_str(&r, "label")?,
            dimension: UomDimension::parse(&rowutil::req_str(&r, "dimension")?)
                .ok_or_else(|| MasterDataError::dependency("uom_dimension_decode"))?,
            base_ratio: rowutil::req_str(&r, "base_ratio")?,
            created_at: rowutil::ts(&r, "created_at")
                .ok_or_else(|| MasterDataError::dependency("created_at_missing"))?,
            row_version: rowutil::req_i64(&r, "row_version")?,
        })
    })
    .transpose()
}

/// Ensure a unit of measure — insert-if-absent keyed by (entity, code);
/// different stored material under the same code is left untouched
/// (callers read it back; a relabel is a separate explicit update).
async fn ensure_uom(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    uom: &UomInput,
) -> Result<(), MasterDataError> {
    if uom.code.trim().is_empty() || uom.code.len() > 31 || uom.label.len() > 127 {
        return Err(MasterDataError::forbidden("invalid_uom_input"));
    }
    tx.execute(rowutil::stmt(
        "INSERT INTO units_of_measure (entity_id, uom_code, label, dimension, base_ratio) \
         VALUES ($1::uuid, $2, $3, $4, COALESCE($5::numeric, 1)) \
         ON CONFLICT (entity_id, uom_code) DO NOTHING",
        vec![
            inv.context.entity_id().to_string().into(),
            uom.code.clone().into(),
            uom.label.clone().into(),
            uom.dimension.as_str().into(),
            uom.base_ratio.clone().into(),
        ],
    ))
    .await?;
    Ok(())
}

/// `commercial.catalog.upsert` — the item keyed by (entity, sku) plus
/// optional unit ensure + price upsert in the same transaction.
pub async fn upsert_item(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    spec: &CatalogItemSpec,
) -> Result<CatalogItem, MasterDataError> {
    if spec.sku.trim().is_empty()
        || spec.sku.len() > 63
        || spec.label.trim().is_empty()
        || spec.label.len() > 255
    {
        return Err(MasterDataError::forbidden("invalid_catalog_item"));
    }
    let entity_id = inv.context.entity_id();
    if let Some(uom) = &spec.uom {
        ensure_uom(tx, inv, uom).await?;
    }
    let uom_code = spec.uom.as_ref().map(|u| u.code.clone());
    let item_id = digest::catalog_item_identity(&entity_id, &spec.sku);

    tx.execute(rowutil::stmt(
        "INSERT INTO catalog_items (catalog_item_id, entity_id, sku, label, description, \
         item_kind, uom_code, status) \
         VALUES ($1::uuid, $2::uuid, $3, $4, $5, $6, $7, 'ACTIVE') \
         ON CONFLICT (entity_id, sku) DO UPDATE SET \
            label = EXCLUDED.label, description = EXCLUDED.description, \
            item_kind = EXCLUDED.item_kind, uom_code = EXCLUDED.uom_code, \
            updated_at = NOW(), row_version = catalog_items.row_version + 1",
        vec![
            item_id.to_string().into(),
            entity_id.to_string().into(),
            spec.sku.clone().into(),
            spec.label.clone().into(),
            spec.description.clone().into(),
            spec.item_kind.as_str().into(),
            uom_code.into(),
        ],
    ))
    .await?;

    if let Some(price) = &spec.price {
        upsert_price(tx, inv, item_id, price).await?;
    }

    get_item_by_id(tx, item_id)
        .await?
        .ok_or_else(|| MasterDataError::dependency("catalog_item_readback"))
}

/// Upsert one price row — keyed (item, list, currency, valid_from).
/// `unit_price` is validated as a non-negative s8 decimal at parse time
/// by the NUMERIC(28,8) column; string form stays canonical end to end.
async fn upsert_price(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    catalog_item_id: Uuid,
    input: &PriceInput,
) -> Result<Price, MasterDataError> {
    if input.price_list.trim().is_empty() || input.price_list.len() > 31 {
        return Err(MasterDataError::forbidden("invalid_price_list"));
    }
    let currency = crate::finance::context::values::CurrencyCode::parse(&input.currency)
        .map_err(|_| MasterDataError::forbidden("invalid_currency_code"))?;
    currency.metadata().map_err(|_| {
        MasterDataError::feature_unavailable(&format!("currency:{}", input.currency))
    })?;
    let price_id = digest::price_identity(
        &catalog_item_id,
        &input.price_list,
        &input.currency.to_uppercase(),
        &input.valid_from,
    );
    tx.execute(rowutil::stmt(
        "INSERT INTO prices (price_id, entity_id, catalog_item_id, price_list, currency, \
         unit_price, valid_from, valid_to) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5, $6::numeric, $7::date, $8::date) \
         ON CONFLICT (catalog_item_id, price_list, currency, valid_from) DO UPDATE SET \
            unit_price = EXCLUDED.unit_price, valid_to = EXCLUDED.valid_to, \
            updated_at = NOW(), row_version = prices.row_version + 1",
        vec![
            price_id.to_string().into(),
            inv.context.entity_id().to_string().into(),
            catalog_item_id.to_string().into(),
            input.price_list.clone().into(),
            input.currency.to_uppercase().into(),
            input.unit_price.clone().into(),
            input.valid_from.clone().into(),
            input.valid_to.clone().into(),
        ],
    ))
    .await?;
    get_price(tx, price_id)
        .await?
        .ok_or_else(|| MasterDataError::dependency("price_readback"))
}

/// Fetch a price row by id.
pub async fn get_price(
    tx: &DatabaseTransaction,
    price_id: Uuid,
) -> Result<Option<Price>, MasterDataError> {
    tx.query_one(rowutil::stmt(
        "SELECT price_id::text, entity_id::text, catalog_item_id::text, price_list, currency, \
         unit_price::text, valid_from::text, valid_to::text, created_at, updated_at, \
         row_version::text FROM prices WHERE price_id = $1::uuid",
        vec![price_id.to_string().into()],
    ))
    .await?
    .map(|r| {
        Ok(Price {
            price_id: rowutil::req_uuid(rowutil::opt_str(&r, "price_id")?, "price_id")?,
            entity_id: rowutil::req_uuid(rowutil::opt_str(&r, "entity_id")?, "entity_id")?,
            catalog_item_id: rowutil::req_uuid(
                rowutil::opt_str(&r, "catalog_item_id")?,
                "catalog_item_id",
            )?,
            price_list: rowutil::req_str(&r, "price_list")?,
            currency: rowutil::req_str(&r, "currency")?,
            unit_price: rowutil::req_str(&r, "unit_price")?,
            valid_from: rowutil::req_str(&r, "valid_from")?,
            valid_to: rowutil::opt_str(&r, "valid_to")?,
            created_at: rowutil::ts(&r, "created_at")
                .ok_or_else(|| MasterDataError::dependency("created_at_missing"))?,
            updated_at: rowutil::ts(&r, "updated_at")
                .ok_or_else(|| MasterDataError::dependency("updated_at_missing"))?,
            row_version: rowutil::req_i64(&r, "row_version")?,
        })
    })
    .transpose()
}
