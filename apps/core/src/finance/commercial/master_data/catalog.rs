//! Catalog — units of measure, catalog items and prices (§10.1 minimum
//! models). Quantities/prices stay `NUMERIC(28,8)` decimal text end to
//! end (contracts/v1/precision-and-rounding.md — s8 never floats).

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::classification::{self, Codes};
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
        hsn_sac: rowutil::opt_str(&row, "hsn_sac")?,
        tax_category: rowutil::opt_str(&row, "tax_category")?,
        inv_item_id: rowutil::opt_uuid(rowutil::opt_str(&row, "inv_item_id")?, "inv_item_id")?,
        created_at: rowutil::ts(&row, "created_at")
            .ok_or_else(|| MasterDataError::dependency("created_at_missing"))?,
        updated_at: rowutil::ts(&row, "updated_at")
            .ok_or_else(|| MasterDataError::dependency("updated_at_missing"))?,
        row_version: rowutil::req_i64(&row, "row_version")?,
    })
}

const ITEM_SELECT: &str =
    "SELECT catalog_item_id::text, entity_id::text, sku, label, description, item_kind, \
     uom_code, status, hsn_sac, tax_category, inv_item_id::text, created_at, updated_at, \
     row_version::text FROM catalog_items";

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

/// Fetch a catalog item by (entity, sku) and lock it for the rest of the
/// transaction.
async fn lock_item(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    sku: &str,
) -> Result<Option<CatalogItem>, MasterDataError> {
    tx.query_one(rowutil::stmt(
        &format!("{ITEM_SELECT} WHERE entity_id = $1::uuid AND sku = $2 FOR UPDATE"),
        vec![entity_id.to_string().into(), sku.into()],
    ))
    .await?
    .map(item_from_row)
    .transpose()
}

/// Fetch one of the entity's catalog items by id and lock it for the rest of
/// the transaction.
pub(super) async fn lock_item_by_id(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    catalog_item_id: Uuid,
) -> Result<Option<CatalogItem>, MasterDataError> {
    tx.query_one(rowutil::stmt(
        &format!(
            "{ITEM_SELECT} WHERE catalog_item_id = $1::uuid AND entity_id = $2::uuid FOR UPDATE"
        ),
        vec![
            catalog_item_id.to_string().into(),
            entity_id.to_string().into(),
        ],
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

/// The entity's active items after a SKU, in SKU order: one page.
pub(super) async fn active_items_after(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    after_sku: &str,
) -> Result<Vec<CatalogItem>, MasterDataError> {
    tx.query_all(rowutil::stmt(
        &format!(
            "{ITEM_SELECT} WHERE entity_id = $1::uuid AND status = 'ACTIVE' \
             AND sku COLLATE \"C\" > $2 ORDER BY sku COLLATE \"C\" LIMIT 500"
        ),
        vec![entity_id.to_string().into(), after_sku.into()],
    ))
    .await?
    .into_iter()
    .map(item_from_row)
    .collect()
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
    // HSN/SAC is 4, 6 or 8 digits and a tax category is a lowercase slug; an
    // empty string clears the stored value (requirement 5.1).
    if let Some(h) = &spec.hsn_sac {
        let ok =
            h.is_empty() || (matches!(h.len(), 4 | 6 | 8) && h.bytes().all(|b| b.is_ascii_digit()));
        if !ok {
            return Err(MasterDataError::forbidden("invalid_hsn_sac"));
        }
    }
    if let Some(c) = &spec.tax_category {
        let b = c.as_bytes();
        let ok = c.is_empty()
            || (b.len() <= 31
                && b[0].is_ascii_lowercase()
                && b.iter().all(|x| {
                    x.is_ascii_lowercase() || x.is_ascii_digit() || matches!(x, b'_' | b'-')
                }));
        if !ok {
            return Err(MasterDataError::forbidden("invalid_tax_category"));
        }
    }
    let entity_id = inv.context.entity_id();
    if let Some(uom) = &spec.uom {
        ensure_uom(tx, inv, uom).await?;
    }
    let uom_code = spec.uom.as_ref().map(|u| u.code.clone());
    let item_id = digest::catalog_item_identity(&entity_id, &spec.sku);
    // The item is locked before it is written, so its history row records the
    // values this write really replaced (`india-tax-depth` requirement 2.8).
    let before = lock_item(tx, entity_id, &spec.sku).await?;
    let codes_before = before.as_ref().map(Codes::of).unwrap_or_default();
    let codes_after = codes_before.patched(spec.hsn_sac.as_deref(), spec.tax_category.as_deref());
    // A code is checked when it, or what kind of item carries it, changes: a
    // rename never fails over a code stored before the dictionary existed.
    let kind_changed = before
        .as_ref()
        .is_some_and(|b| b.item_kind != spec.item_kind);
    if codes_after.hsn_sac != codes_before.hsn_sac || kind_changed {
        codes_after.check_code(spec.item_kind)?;
    }

    tx.execute(rowutil::stmt(
        "INSERT INTO catalog_items (catalog_item_id, entity_id, sku, label, description, \
         item_kind, uom_code, status, hsn_sac, tax_category) \
         VALUES ($1::uuid, $2::uuid, $3, $4, $5, $6, $7, 'ACTIVE', NULLIF($8::text, ''), \
                 NULLIF($9::text, '')) \
         ON CONFLICT (entity_id, sku) DO UPDATE SET \
            label = EXCLUDED.label, description = EXCLUDED.description, \
            item_kind = EXCLUDED.item_kind, uom_code = EXCLUDED.uom_code, \
            hsn_sac = CASE WHEN $8::text IS NULL THEN catalog_items.hsn_sac \
                           ELSE NULLIF($8::text, '') END, \
            tax_category = CASE WHEN $9::text IS NULL THEN catalog_items.tax_category \
                                ELSE NULLIF($9::text, '') END, \
            updated_at = NOW(), row_version = catalog_items.row_version + 1",
        vec![
            item_id.to_string().into(),
            entity_id.to_string().into(),
            spec.sku.clone().into(),
            spec.label.clone().into(),
            spec.description.clone().into(),
            spec.item_kind.as_str().into(),
            uom_code.into(),
            spec.hsn_sac.clone().into(),
            spec.tax_category.clone().into(),
        ],
    ))
    .await?;

    classification::record(
        tx,
        inv,
        &classification::Change {
            catalog_item_id: item_id,
            before: &codes_before,
            after: &codes_after,
            writer: classification::Writer::Upsert,
            confidence: None,
            rationale: None,
        },
    )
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

/// `commercial.catalog.link_stock` — link a catalog item to the one stock item it
/// is tracked as, or unlink it. The stock item must exist in this entity, carry
/// the same SKU, and not be linked to another catalog item; a service cannot be
/// linked to stock (requirement 5.2).
pub async fn link_stock(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    spec: &super::types::CatalogLinkSpec,
) -> Result<CatalogItem, MasterDataError> {
    let entity_id = inv.context.entity_id();
    let locked = tx
        .query_one(rowutil::stmt(
            "SELECT catalog_item_id::text AS id FROM catalog_items \
             WHERE catalog_item_id = $1::uuid AND entity_id = $2::uuid FOR UPDATE",
            vec![
                spec.catalog_item_id.to_string().into(),
                entity_id.to_string().into(),
            ],
        ))
        .await?;
    if locked.is_none() {
        return Err(MasterDataError::not_found(
            "catalog_items",
            spec.catalog_item_id,
        ));
    }
    let item = get_item_by_id(tx, spec.catalog_item_id)
        .await?
        .ok_or_else(|| MasterDataError::not_found("catalog_items", spec.catalog_item_id))?;
    if item.row_version != spec.expected_version {
        return Err(MasterDataError::version_conflict(
            "catalog_items",
            spec.catalog_item_id,
        ));
    }
    if let Some(stock_id) = spec.inv_item_id {
        if item.item_kind != CatalogItemKind::Good {
            return Err(MasterDataError::forbidden("service_cannot_have_stock"));
        }
        let stock = tx
            .query_one(rowutil::stmt(
                "SELECT sku FROM inv_items WHERE item_id = $1::uuid AND entity_id = $2::uuid",
                vec![stock_id.to_string().into(), entity_id.to_string().into()],
            ))
            .await?
            .ok_or_else(|| MasterDataError::not_found("inv_items", stock_id))?;
        if rowutil::req_str(&stock, "sku")? != item.sku {
            return Err(MasterDataError::forbidden("stock_sku_mismatch"));
        }
        let other = tx
            .query_one(rowutil::stmt(
                "SELECT 1 AS x FROM catalog_items \
                 WHERE inv_item_id = $1::uuid AND catalog_item_id <> $2::uuid",
                vec![
                    stock_id.to_string().into(),
                    spec.catalog_item_id.to_string().into(),
                ],
            ))
            .await?;
        if other.is_some() {
            return Err(MasterDataError::forbidden("stock_already_linked"));
        }
    }
    tx.execute(rowutil::stmt(
        "UPDATE catalog_items SET inv_item_id = $2::uuid, updated_at = NOW(), \
         row_version = row_version + 1 WHERE catalog_item_id = $1::uuid",
        vec![
            spec.catalog_item_id.to_string().into(),
            spec.inv_item_id.map(|u| u.to_string()).into(),
        ],
    ))
    .await?;
    get_item_by_id(tx, spec.catalog_item_id)
        .await?
        .ok_or_else(|| MasterDataError::dependency("catalog_item_readback"))
}
