//! `inventory.replenishment.set` — the reorder rule of one stock item in one
//! warehouse (requirement 6.1): reorder point, reorder quantity, lead time and
//! an optional preferred vendor, or the clearing of the rule.
//!
//! A rule is configuration, not history. It moves under optimistic concurrency
//! (`expected_version`, 0 when the caller read no rule) and every change
//! returns the values it replaced, which the command receipt and audit row
//! keep. Every id is resolved within the caller's entity, so an id of another
//! entity is the same `not_found` as an unknown one.

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::error::InventoryError;
use super::rowutil as ru;
use super::types::{ReplenishmentRule, ReplenishmentSetSpec, ResourceLifecycle};
use super::{rows, stock};
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;

/// The largest value NUMERIC(28,8) holds in its integer part.
const MAX_QUANTITY: &str = "99999999999999999999";

/// A stored rule as the command saw it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredRule {
    pub item_id: Uuid,
    pub warehouse_id: Uuid,
    pub reorder_point: Decimal,
    pub reorder_qty: Decimal,
    pub lead_time_days: i32,
    pub preferred_vendor_party_id: Option<Uuid>,
    pub row_version: i64,
}

impl StoredRule {
    /// The rule as JSON: quantities as plain decimal text.
    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "item_id": self.item_id.to_string(),
            "warehouse_id": self.warehouse_id.to_string(),
            "reorder_point": self.reorder_point.normalize().to_string(),
            "reorder_qty": self.reorder_qty.normalize().to_string(),
            "lead_time_days": self.lead_time_days,
            "preferred_vendor_party_id": self.preferred_vendor_party_id.map(|v| v.to_string()),
            "row_version": self.row_version,
        })
    }
}

/// What the command did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplenishmentOutcome {
    pub item_id: Uuid,
    pub warehouse_id: Uuid,
    /// The rule now in force; `None` after a clear.
    pub rule: Option<StoredRule>,
    /// The rule that was replaced or cleared; `None` for a new rule.
    pub previous: Option<StoredRule>,
}

const RULE_COLUMNS: &str = "item_id::text AS item_id, warehouse_id::text AS warehouse_id, \
     reorder_point::text AS reorder_point, reorder_qty::text AS reorder_qty, \
     lead_time_days::text AS lead_time_days, \
     preferred_vendor_party_id::text AS preferred_vendor_party_id, \
     row_version::text AS row_version";

fn decode_rule(row: &sea_orm::QueryResult) -> Result<StoredRule, InventoryError> {
    let dec = |col: &str| -> Result<Decimal, InventoryError> {
        ru::req_str(row, col)?
            .parse()
            .map_err(|_| InventoryError::dependency(format!("{col}_decode")))
    };
    Ok(StoredRule {
        item_id: ru::req_uuid(row, "item_id")?,
        warehouse_id: ru::req_uuid(row, "warehouse_id")?,
        reorder_point: dec("reorder_point")?,
        reorder_qty: dec("reorder_qty")?,
        lead_time_days: i32::try_from(ru::req_i64(row, "lead_time_days")?)
            .map_err(|_| InventoryError::dependency("lead_time_days_decode"))?,
        preferred_vendor_party_id: ru::opt_uuid(row, "preferred_vendor_party_id")?,
        row_version: ru::req_i64(row, "row_version")?,
    })
}

async fn get_rule_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    item_id: &Uuid,
    warehouse_id: &Uuid,
) -> Result<Option<StoredRule>, InventoryError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {RULE_COLUMNS} FROM inv_replenishment_rules \
                 WHERE entity_id = $1::uuid AND item_id = $2::uuid AND warehouse_id = $3::uuid \
                 FOR UPDATE"
            ),
            vec![
                entity_id.to_string().into(),
                item_id.to_string().into(),
                warehouse_id.to_string().into(),
            ],
        ))
        .await
        .map_err(InventoryError::storage)?;
    row.map(|r| decode_rule(&r)).transpose()
}

/// The vendor must be a party of the caller's entity that is active and carries
/// a live VENDOR role. A party of another entity is `not_found`.
async fn resolve_vendor(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    party_id: &Uuid,
) -> Result<(), InventoryError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT p.status, \
                    EXISTS (SELECT 1 FROM party_roles r WHERE r.party_id = p.party_id \
                              AND r.role = 'VENDOR' AND r.closed_at IS NULL)::text AS is_vendor \
             FROM parties p WHERE p.entity_id = $1::uuid AND p.party_id = $2::uuid",
            vec![entity_id.to_string().into(), party_id.to_string().into()],
        ))
        .await
        .map_err(InventoryError::storage)?
        .ok_or_else(|| InventoryError::not_found("parties", party_id))?;
    if ru::req_str(&row, "status")? != "ACTIVE" {
        return Err(InventoryError::forbidden("party_inactive"));
    }
    if ru::req_str(&row, "is_vendor")? != "true" {
        return Err(InventoryError::forbidden("party_not_vendor"));
    }
    Ok(())
}

fn validate(rule: &ReplenishmentRule) -> Result<(), InventoryError> {
    let ceiling: Decimal = MAX_QUANTITY
        .parse()
        .map_err(|_| InventoryError::dependency("max_quantity_decode"))?;
    let fits = |v: &Decimal| v.normalize().scale() <= 8 && *v <= ceiling;
    if rule.reorder_point < Decimal::ZERO || !fits(&rule.reorder_point) {
        return Err(InventoryError::forbidden("reorder_point_invalid"));
    }
    if rule.reorder_qty <= Decimal::ZERO || !fits(&rule.reorder_qty) {
        return Err(InventoryError::forbidden("reorder_qty_invalid"));
    }
    if !(0..=365).contains(&rule.lead_time_days) {
        return Err(InventoryError::forbidden("lead_time_invalid"));
    }
    Ok(())
}

/// Set or clear the rule of (item, warehouse). `expected_version` is the version
/// the caller read, 0 when it read no rule. The order is: the rule's values are
/// validated, every id is resolved within the entity, the warehouse is held
/// `FOR SHARE` (a rule never lands in a warehouse that is being deactivated),
/// the rule row is locked, and only then is the version compared.
pub async fn set_replenishment(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &ReplenishmentSetSpec,
) -> Result<ReplenishmentOutcome, InventoryError> {
    let entity_id = ctx.entity_id();
    if let Some(rule) = &spec.rule {
        validate(rule)?;
    }
    if spec.expected_version < 0 {
        return Err(InventoryError::forbidden("expected_version_invalid"));
    }
    // Setting a rule needs a live item and a live warehouse of this entity.
    // Clearing needs neither, only the ones of this entity: a foreign id has no
    // rule here and is `not_found` below.
    if spec.rule.is_some() {
        stock::resolve_item(tx, &entity_id, &spec.item_id).await?;
        let warehouse = rows::get_warehouse_for_share(tx, &entity_id, &spec.warehouse_id)
            .await?
            .ok_or_else(|| InventoryError::not_found("inv_warehouses", spec.warehouse_id))?;
        if warehouse.lifecycle != ResourceLifecycle::Active {
            return Err(InventoryError::forbidden(format!(
                "warehouse_inactive:{}",
                warehouse.warehouse_id
            )));
        }
    }
    if let Some(vendor) = spec.rule.as_ref().and_then(|r| r.preferred_vendor_party_id) {
        resolve_vendor(tx, &entity_id, &vendor).await?;
    }
    let current = get_rule_for_update(tx, &entity_id, &spec.item_id, &spec.warehouse_id).await?;
    let current_version = current.as_ref().map_or(0, |c| c.row_version);
    let conflict = || {
        InventoryError::version_conflict(
            "inv_replenishment_rules",
            format!("{}:{}", spec.item_id, spec.warehouse_id),
        )
    };
    let Some(rule) = &spec.rule else {
        let Some(previous) = current else {
            return Err(InventoryError::not_found(
                "inv_replenishment_rules",
                format!("{}:{}", spec.item_id, spec.warehouse_id),
            ));
        };
        if previous.row_version != spec.expected_version {
            return Err(conflict());
        }
        tx.execute(ru::stmt(
            "DELETE FROM inv_replenishment_rules \
             WHERE entity_id = $1::uuid AND item_id = $2::uuid AND warehouse_id = $3::uuid",
            vec![
                entity_id.to_string().into(),
                spec.item_id.to_string().into(),
                spec.warehouse_id.to_string().into(),
            ],
        ))
        .await
        .map_err(InventoryError::storage)?;
        return Ok(ReplenishmentOutcome {
            item_id: spec.item_id,
            warehouse_id: spec.warehouse_id,
            rule: None,
            previous: Some(previous),
        });
    };
    if current_version != spec.expected_version {
        return Err(conflict());
    }
    let vendor = rule
        .preferred_vendor_party_id
        .map(|v| sea_orm::Value::String(Some(Box::new(v.to_string()))))
        .unwrap_or(sea_orm::Value::String(None));
    let written = match &current {
        Some(_) => {
            tx.query_one(ru::stmt(
                &format!(
                    "UPDATE inv_replenishment_rules SET reorder_point = $4::numeric, \
                         reorder_qty = $5::numeric, lead_time_days = $6::int, \
                         preferred_vendor_party_id = $7::uuid, updated_command_id = $8::uuid, \
                         row_version = row_version + 1, updated_at = NOW() \
                     WHERE entity_id = $1::uuid AND item_id = $2::uuid \
                       AND warehouse_id = $3::uuid \
                     RETURNING {RULE_COLUMNS}"
                ),
                rule_params(&entity_id, spec, rule, &inv.command_id, vendor),
            ))
            .await
        }
        None => {
            tx.query_one(ru::stmt(
                &format!(
                    "INSERT INTO inv_replenishment_rules \
                         (entity_id, item_id, warehouse_id, reorder_point, reorder_qty, \
                          lead_time_days, preferred_vendor_party_id, created_command_id, \
                          updated_command_id) \
                     VALUES ($1::uuid, $2::uuid, $3::uuid, $4::numeric, $5::numeric, $6::int, \
                             $7::uuid, $8::uuid, $8::uuid) \
                     ON CONFLICT (entity_id, item_id, warehouse_id) DO NOTHING \
                     RETURNING {RULE_COLUMNS}"
                ),
                rule_params(&entity_id, spec, rule, &inv.command_id, vendor),
            ))
            .await
        }
    }
    .map_err(InventoryError::storage)?;
    // A concurrent first insert of the same rule wins the primary key; the loser
    // read no rule and is told the rule moved.
    let row = written.ok_or_else(conflict)?;
    Ok(ReplenishmentOutcome {
        item_id: spec.item_id,
        warehouse_id: spec.warehouse_id,
        rule: Some(decode_rule(&row)?),
        previous: current,
    })
}

fn rule_params(
    entity_id: &Uuid,
    spec: &ReplenishmentSetSpec,
    rule: &ReplenishmentRule,
    command_id: &Uuid,
    vendor: sea_orm::Value,
) -> Vec<sea_orm::Value> {
    vec![
        entity_id.to_string().into(),
        spec.item_id.to_string().into(),
        spec.warehouse_id.to_string().into(),
        rule.reorder_point.normalize().to_string().into(),
        rule.reorder_qty.normalize().to_string().into(),
        rule.lead_time_days.into(),
        vendor,
        command_id.to_string().into(),
    ]
}
