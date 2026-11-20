//! The master-data commands — items, warehouses, locations, the
//! costing-policy version row, and source-document registration. All
//! dedupe onto deterministic identities: an identical re-registration
//! under a fresh key returns the existing row (`created: false`); a
//! collision under different material is an `IDEMPOTENCY_CONFLICT`.

use sea_orm::{ConnectionTrait, DatabaseTransaction};

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;
use crate::finance::context;

use super::digest;
use super::error::InventoryError;
use super::rows;
use super::stock;
use super::types::*;

/// A create-or-dedupe outcome — `created` distinguishes a fresh write
/// from a replayed-equivalent registration.
pub struct Registered<T> {
    pub row: T,
    pub created: bool,
}

/// `inventory.item.create` — register a stockable item: its base UOM,
/// the `NON_NEGATIVE` stock policy (the only implemented vocabulary —
/// anything else is `feature_unavailable`), and the three ledger
/// accounts the lane posts against.
pub async fn create_item(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &ItemCreateSpec,
) -> Result<Registered<Item>, InventoryError> {
    let entity_id = ctx.entity_id();
    let sku = stock::normalize_code(&spec.sku);
    if sku.is_empty() {
        return Err(InventoryError::forbidden("sku_empty"));
    }
    let base_uom = stock::normalize_uom(&spec.base_uom);
    if base_uom.is_empty() {
        return Err(InventoryError::forbidden("base_uom_empty"));
    }
    let stock_policy = match spec.stock_policy.as_deref() {
        None | Some("NON_NEGATIVE") => StockPolicy::NonNegative,
        Some(other) => {
            return Err(InventoryError::feature_unavailable(&format!(
                "stock_policy:{other}"
            )))
        }
    };
    let name = spec.name.trim();
    if name.is_empty() {
        return Err(InventoryError::forbidden("name_empty"));
    }
    // The posting accounts must exist (the bridge will refuse inactive
    // numbers at journal time, but an unregistered id is the lane's own
    // validation fault).
    for (account, label) in [
        (spec.inventory_account_id, "inventory_account"),
        (spec.cogs_account_id, "cogs_account"),
        (spec.adjustment_account_id, "adjustment_account"),
    ] {
        if rows::account_number_of(tx, &account).await?.is_none() {
            return Err(InventoryError::not_found(
                "chart_of_accounts",
                format!("{label}:{account}"),
            ));
        }
    }
    for u in &spec.uom_conversions {
        let uom = stock::normalize_uom(&u.uom);
        if uom.is_empty() {
            return Err(InventoryError::forbidden("uom_empty"));
        }
        if uom == base_uom {
            return Err(InventoryError::forbidden("uom_is_base"));
        }
        if u.per_base.normalize().scale() > 8 || u.per_base <= rust_decimal::Decimal::ZERO {
            return Err(InventoryError::forbidden("uom_per_base_invalid"));
        }
    }

    let item_id = digest::item_identity(&entity_id, &sku);
    if let Some(existing) = rows::get_item(tx, &entity_id, &item_id).await? {
        let same = existing.base_uom == base_uom
            && existing.stock_policy == stock_policy
            && existing.inventory_account_id == spec.inventory_account_id
            && existing.cogs_account_id == spec.cogs_account_id
            && existing.adjustment_account_id == spec.adjustment_account_id
            && existing.name == name;
        if !same {
            return Err(InventoryError::idempotency_conflict("inv_items", &sku));
        }
        return Ok(Registered {
            row: existing,
            created: false,
        });
    }

    let item = Item {
        item_id,
        entity_id,
        sku,
        name: name.to_string(),
        base_uom,
        stock_policy,
        inventory_account_id: spec.inventory_account_id,
        cogs_account_id: spec.cogs_account_id,
        adjustment_account_id: spec.adjustment_account_id,
        lifecycle: ResourceLifecycle::Active,
        row_version: 0,
        created_at: chrono::Utc::now(),
        updated_at: chrono::Utc::now(),
    };
    rows::insert_item(tx, &item, &inv.command_id).await?;
    for u in &spec.uom_conversions {
        rows::insert_uom_conversion(
            tx,
            &item.item_id,
            &stock::normalize_uom(&u.uom),
            &u.per_base.normalize(),
            &inv.command_id,
        )
        .await?;
    }
    Ok(Registered {
        row: item,
        created: true,
    })
}

/// `inventory.item.update` — the mutable facts only (name, account
/// triple, deactivation, more UOM conversions). Identity facts
/// (`sku`, `base_uom`, `stock_policy`) are write-once — the guard
/// enforces it beneath the lane too.
pub async fn update_item(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &ItemUpdateSpec,
) -> Result<Item, InventoryError> {
    let entity_id = ctx.entity_id();
    let mut item = rows::get_item_for_update(tx, &entity_id, &spec.item_id)
        .await?
        .ok_or_else(|| InventoryError::not_found("inv_items", spec.item_id))?;
    if let Some(name) = &spec.name {
        let name = name.trim();
        if name.is_empty() {
            return Err(InventoryError::forbidden("name_empty"));
        }
        item.name = name.to_string();
    }
    for (account, slot) in [
        (spec.inventory_account_id, "inventory"),
        (spec.cogs_account_id, "cogs"),
        (spec.adjustment_account_id, "adjustment"),
    ] {
        if let Some(a) = account {
            if rows::account_number_of(tx, &a).await?.is_none() {
                return Err(InventoryError::not_found(
                    "chart_of_accounts",
                    format!("{slot}:{a}"),
                ));
            }
            match slot {
                "inventory" => item.inventory_account_id = a,
                "cogs" => item.cogs_account_id = a,
                _ => item.adjustment_account_id = a,
            }
        }
    }
    if let Some(active) = spec.active {
        if item.lifecycle == ResourceLifecycle::Inactive && active {
            // INACTIVE is terminal — the guard refuses resurrection;
            // surface it as a typed refusal, not a storage error.
            return Err(InventoryError::forbidden("item_lifecycle_terminal"));
        }
        if !active {
            item.lifecycle = ResourceLifecycle::Inactive;
        }
    }
    item.row_version += 1;
    rows::update_item(tx, &item).await?;
    for u in &spec.uom_conversions {
        let uom = stock::normalize_uom(&u.uom);
        if uom.is_empty() || uom == item.base_uom || u.per_base.normalize().scale() > 8 {
            return Err(InventoryError::forbidden("uom_conversion_invalid"));
        }
        rows::insert_uom_conversion(
            tx,
            &item.item_id,
            &uom,
            &u.per_base.normalize(),
            &inv.command_id,
        )
        .await?;
    }
    Ok(item)
}

/// `inventory.warehouse.create` — registers the warehouse and its
/// default `MAIN` location (the balance/movement grain resolves through
/// it when callers name only a warehouse). Dedupe: same code + same
/// name returns the existing pair; a deactivated warehouse keeps its code
/// and is refused (`warehouse_code_inactive:<code>`).
pub async fn create_warehouse(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &WarehouseCreateSpec,
) -> Result<Registered<Warehouse>, InventoryError> {
    let entity_id = ctx.entity_id();
    let code = stock::normalize_code(&spec.code);
    if code.is_empty() {
        return Err(InventoryError::forbidden("code_empty"));
    }
    let name = spec.name.trim();
    if name.is_empty() {
        return Err(InventoryError::forbidden("name_empty"));
    }
    let warehouse_id = digest::warehouse_identity(&entity_id, &code);
    if let Some(existing) = rows::get_warehouse(tx, &entity_id, &warehouse_id).await? {
        // A deactivated warehouse is terminal and keeps its code: handing it
        // back as a successful create would look like a new, usable warehouse.
        if existing.lifecycle != ResourceLifecycle::Active {
            return Err(InventoryError::forbidden(format!(
                "warehouse_code_inactive:{}",
                existing.code
            )));
        }
        if existing.name != name {
            return Err(InventoryError::idempotency_conflict(
                "inv_warehouses",
                &code,
            ));
        }
        return Ok(Registered {
            row: existing,
            created: false,
        });
    }
    let warehouse = Warehouse {
        warehouse_id,
        entity_id,
        code,
        name: name.to_string(),
        lifecycle: ResourceLifecycle::Active,
        row_version: 0,
        created_at: chrono::Utc::now(),
        updated_at: chrono::Utc::now(),
    };
    rows::insert_warehouse(tx, &warehouse, &inv.command_id).await?;
    let location = Location {
        location_id: digest::location_identity(&warehouse_id, "MAIN"),
        entity_id,
        warehouse_id,
        code: "MAIN".to_string(),
        is_default: true,
        lifecycle: ResourceLifecycle::Active,
        row_version: 0,
    };
    rows::insert_location(tx, &location, &inv.command_id).await?;
    Ok(Registered {
        row: warehouse,
        created: true,
    })
}

/// `inventory.location.create` — a non-default bin inside a warehouse.
/// (Swapping a warehouse's default is deliberately unsupported in v1 —
/// the guard records the bound `is_default` as write-once.)
pub async fn create_location(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &LocationCreateSpec,
) -> Result<Registered<Location>, InventoryError> {
    let entity_id = ctx.entity_id();
    if spec.is_default == Some(true) {
        return Err(InventoryError::feature_unavailable("default_location_swap"));
    }
    let code = stock::normalize_code(&spec.code);
    if code.is_empty() {
        return Err(InventoryError::forbidden("code_empty"));
    }
    let warehouse = rows::get_warehouse_for_share(tx, &entity_id, &spec.warehouse_id)
        .await?
        .ok_or_else(|| InventoryError::not_found("inv_warehouses", spec.warehouse_id))?;
    if warehouse.lifecycle != ResourceLifecycle::Active {
        return Err(InventoryError::forbidden(format!(
            "warehouse_inactive:{}",
            warehouse.warehouse_id
        )));
    }
    let location_id = digest::location_identity(&spec.warehouse_id, &code);
    if let Some(existing) = rows::get_location(tx, &entity_id, &location_id).await? {
        return Ok(Registered {
            row: existing,
            created: false,
        });
    }
    let location = Location {
        location_id,
        entity_id,
        warehouse_id: spec.warehouse_id,
        code,
        is_default: false,
        lifecycle: ResourceLifecycle::Active,
        row_version: 0,
    };
    rows::insert_location(tx, &location, &inv.command_id).await?;
    Ok(Registered {
        row: location,
        created: true,
    })
}

/// `inventory.warehouse.deactivate` — the terminal `ACTIVE -> INACTIVE`
/// step the warehouse guard already permits. The warehouse is resolved
/// within the caller's entity (a foreign id is the same `not_found` as an
/// unknown one) and locked `FOR UPDATE`; every movement that places stock
/// in it holds the row `FOR SHARE`, so the holdings checked below cannot
/// change underneath the decision. It refuses `warehouse_has_stock` while
/// any balance holds a quantity and `warehouse_has_transit` while a transfer
/// from or to it is in transit. Locations keep their own lifecycle: an
/// inactive warehouse already refuses every movement at its locations.
pub async fn deactivate_warehouse(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    spec: &WarehouseDeactivateSpec,
) -> Result<Warehouse, InventoryError> {
    let entity_id = ctx.entity_id();
    let mut warehouse = rows::get_warehouse_for_update(tx, &entity_id, &spec.warehouse_id)
        .await?
        .ok_or_else(|| InventoryError::not_found("inv_warehouses", spec.warehouse_id))?;
    if warehouse.lifecycle != ResourceLifecycle::Active {
        return Err(InventoryError::forbidden(format!(
            "warehouse_inactive:{}",
            warehouse.warehouse_id
        )));
    }
    let (has_stock, has_transit) =
        rows::warehouse_holdings(tx, &entity_id, &warehouse.warehouse_id).await?;
    if has_stock {
        return Err(InventoryError::forbidden("warehouse_has_stock"));
    }
    if has_transit {
        return Err(InventoryError::forbidden("warehouse_has_transit"));
    }
    warehouse.lifecycle = ResourceLifecycle::Inactive;
    warehouse.row_version += 1;
    rows::update_warehouse(tx, &warehouse).await?;
    Ok(warehouse)
}

/// `inventory.costing_policy.set` — declare the entity's costing policy
/// for a book. The method vocabulary is `WEIGHTED_AVERAGE` ONLY —
/// anything else is `feature_unavailable`, never coerced. Each set
/// writes the next version and supersedes the previous active row; all
/// movements stamp the version they folded under.
pub async fn set_costing_policy(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &CostingPolicySetSpec,
) -> Result<CostingPolicy, InventoryError> {
    let entity_id = ctx.entity_id();
    let method = match spec.method.as_deref() {
        None | Some("WEIGHTED_AVERAGE") => CostingMethod::WeightedAverage,
        Some(other) => {
            return Err(InventoryError::feature_unavailable(&format!(
                "costing_method:{other}"
            )))
        }
    };
    // The book must exist and belong to the entity (the same check the
    // posting bridge applies).
    let book = context::get_book(tx, spec.book_id)
        .await?
        .ok_or_else(|| InventoryError::not_found("books", spec.book_id))?;
    if book.entity_id != entity_id {
        return Err(InventoryError::forbidden("book_scope_mismatch"));
    }
    // Serialize competing `set`s on the (entity, book) pair with a plain
    // row lock on the active policy when one exists.
    if let Some(current) = rows::active_costing_policy(tx, &entity_id, &spec.book_id).await? {
        let _ = tx
            .execute(super::rowutil::stmt(
                "SELECT policy_id FROM inv_costing_policies WHERE policy_id = $1::uuid FOR UPDATE",
                vec![current.policy_id.to_string().into()],
            ))
            .await
            .map_err(InventoryError::storage)?;
    }
    let version = rows::max_policy_version(tx, &entity_id, &spec.book_id).await? + 1;
    rows::deactivate_costing_policies(tx, &entity_id, &spec.book_id).await?;
    let policy = CostingPolicy {
        policy_id: digest::costing_policy_identity(&entity_id, &spec.book_id, version),
        entity_id,
        book_id: spec.book_id,
        method,
        version,
        is_active: true,
        effective_from: spec.effective_from,
    };
    rows::insert_costing_policy(tx, &policy, &inv.command_id).await?;
    Ok(policy)
}

/// `inventory.source_document.register` — the external origin a
/// movement/reservation binds to, plus its typed lines. Documents with
/// an `external_ref` dedupe on (entity, kind, ref); a ref-less document
/// is unique per command.
pub async fn register_source_document(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &SourceDocumentRegisterSpec,
) -> Result<Registered<SourceDocument>, InventoryError> {
    let entity_id = ctx.entity_id();
    let external_ref = spec
        .external_ref
        .as_deref()
        .map(|r| r.trim().to_string())
        .filter(|r| !r.is_empty());
    let source_document_id = match &external_ref {
        Some(r) => digest::source_document_identity(&entity_id, spec.kind.as_str(), r),
        None => digest::command_row_identity(&inv.command_id, "source-document:0"),
    };
    if let Some(existing) = rows::get_source_document(tx, &entity_id, &source_document_id).await? {
        return Ok(Registered {
            row: existing,
            created: false,
        });
    }
    // Line validation before any write — a bad line aborts the whole
    // registration.
    let mut ordinals = std::collections::BTreeSet::new();
    for (i, l) in spec.lines.iter().enumerate() {
        let item = rows::get_item(tx, &entity_id, &l.item_id)
            .await?
            .ok_or_else(|| InventoryError::not_found("inv_items", l.item_id))?;
        let uom = l
            .uom
            .as_deref()
            .map(stock::normalize_uom)
            .unwrap_or_else(|| item.base_uom.clone());
        stock::base_qty(tx, &item, l.qty, Some(&uom)).await?;
        let ordinal = i32::try_from(i + 1).map_err(|_| InventoryError::dependency("ordinal"))?;
        if !ordinals.insert(ordinal) {
            return Err(InventoryError::forbidden("line_ordinal_duplicate"));
        }
    }

    let doc = SourceDocument {
        source_document_id,
        entity_id,
        kind: spec.kind,
        external_ref,
        party_id: spec.party_id,
        header_id: spec.header_id,
        lifecycle: SourceDocumentLifecycle::Active,
        row_version: 0,
    };
    rows::insert_source_document(tx, &doc, &inv.command_id).await?;
    for (i, l) in spec.lines.iter().enumerate() {
        let item = rows::get_item(tx, &entity_id, &l.item_id)
            .await?
            .ok_or_else(|| InventoryError::not_found("inv_items", l.item_id))?;
        let ordinal = i32::try_from(i + 1).map_err(|_| InventoryError::dependency("ordinal"))?;
        rows::insert_source_line(
            tx,
            &SourceDocumentLine {
                source_line_id: digest::source_line_identity(&source_document_id, ordinal),
                entity_id,
                source_document_id,
                ordinal,
                item_id: l.item_id,
                qty: l.qty,
                uom: l
                    .uom
                    .as_deref()
                    .map(stock::normalize_uom)
                    .unwrap_or_else(|| item.base_uom.clone()),
                unit_cost: l.unit_cost,
            },
            &inv.command_id,
        )
        .await?;
    }
    Ok(Registered {
        row: doc,
        created: true,
    })
}
