//! `dimension_definitions` / `dimension_values` / `dimension_sets` /
//! `dimension_set_members` — the canonical-set model (handoff §5.2).
//!
//! A **dimension set** is an immutable, content-addressed bag of
//! `dimension:value` members. Its identity is the canonical digest
//!
//! ```text
//! digest = sha256("ds1|" + join("|", sorted("dim_code:value_code")))  hex
//! ```
//!
//! — members sorted by `(dimension_code, value_code)`, each rendered
//! `dim_code:value_code`. Same members ⇒ same digest ⇒ same set row
//! (`UNIQUE(entity_id, digest)`); different member **labels** do not affect
//! identity — the member row carries `label_snapshot` for audit, and set
//! identity is pure membership.
//!
//! Ownership: `dimension_values` carry a composite `(entity_id,
//! dimension_id)` FK back to `dimension_definitions`, so a value cannot
//! silently attach to another entity's dimension. [`verify_member`]
//! additionally re-checks `dimension.entity_id == value.entity_id ==
//! set.entity_id` at construction — the digest binds members by code, the
//! FKs bind them by row identity.

use sea_orm::{ConnectionTrait, DatabaseTransaction, Statement};
use uuid::Uuid;

use super::digest::{canonical_set_digest, MemberSpec};
use super::error::ContextError;

/// A dimension definition (e.g. `COST_CENTER`, `REGION`).
#[derive(Debug, Clone, PartialEq)]
pub struct DimensionDefinition {
    pub id: Uuid,
    pub entity_id: Uuid,
    /// Stable business code — `UPPER_SNAKE`, unique within the entity.
    pub code: String,
    pub name: String,
    pub version: i32,
}

/// A value inside one dimension (e.g. `NORTH` inside `REGION`).
#[derive(Debug, Clone, PartialEq)]
pub struct DimensionValue {
    pub id: Uuid,
    pub entity_id: Uuid,
    pub dimension_id: Uuid,
    pub code: String,
    pub label: String,
    pub version: i32,
}

/// A content-addressed dimension set — immutable once created.
#[derive(Debug, Clone, PartialEq)]
pub struct DimensionSet {
    pub id: Uuid,
    pub entity_id: Uuid,
    /// Hex sha256 of the canonical member encoding — the set's identity.
    pub digest: String,
    pub member_count: i32,
    pub version: i32,
}

/// One member row of a set: `label_snapshot` freezes the value's label at
/// attach time for audit rendering (labels may be renamed later).
#[derive(Debug, Clone, PartialEq)]
pub struct DimensionSetMember {
    pub set_id: Uuid,
    pub dimension_id: Uuid,
    pub value_id: Uuid,
    pub dimension_code: String,
    pub value_code: String,
    pub label_snapshot: String,
}

/// Create a dimension definition.
pub async fn create_dimension(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    code: &str,
    name: &str,
) -> Result<DimensionDefinition, ContextError> {
    tx.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "INSERT INTO dimension_definitions (entity_id, code, name) \
         VALUES ($1::uuid, $2, $3)",
        [entity_id.to_string().into(), code.into(), name.into()],
    ))
    .await?;
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT id::text, entity_id::text, code, name, version \
             FROM dimension_definitions WHERE entity_id = $1::uuid AND code = $2",
            [entity_id.to_string().into(), code.into()],
        ))
        .await?;
    row.map(|r| row_to_definition(&r))
        .transpose()?
        .ok_or_else(|| ContextError::retryable("dimension_insert_readback"))
}

/// Create a value inside a dimension — `entity_id` must equal the
/// definition's entity (ownership check before the composite FK can bite).
pub async fn create_dimension_value(
    tx: &DatabaseTransaction,
    dimension_id: Uuid,
    entity_id: Uuid,
    code: &str,
    label: &str,
) -> Result<DimensionValue, ContextError> {
    let dim = get_dimension(tx, dimension_id)
        .await?
        .ok_or_else(|| ContextError::not_found("dimension_definitions", dimension_id))?;
    if dim.entity_id != entity_id {
        return Err(ContextError::not_found(
            "dimension_definitions",
            dimension_id,
        ));
    }
    tx.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "INSERT INTO dimension_values (entity_id, dimension_id, code, label) \
         VALUES ($1::uuid, $2::uuid, $3, $4)",
        [
            entity_id.to_string().into(),
            dimension_id.to_string().into(),
            code.into(),
            label.into(),
        ],
    ))
    .await?;
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT id::text, entity_id::text, dimension_id::text, code, label, version \
             FROM dimension_values WHERE dimension_id = $1::uuid AND code = $2",
            [dimension_id.to_string().into(), code.into()],
        ))
        .await?;
    row.map(|r| row_to_value(&r))
        .transpose()?
        .ok_or_else(|| ContextError::retryable("value_insert_readback"))
}

/// Build (or fetch by digest) a dimension set for `entity_id`.
///
/// Members resolve through `(entity_id, dimension_code)` → definition, then
/// `(dimension_id, value_code)` → value; a value that doesn't exist for
/// this entity is `RESOURCE_NOT_FOUND`. The set row is inserted only on a
/// fresh digest — an existing digest returns the stored set (idempotent:
/// same members ⇒ same set).
pub async fn ensure_dimension_set(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    members: &[MemberSpec],
) -> Result<DimensionSet, ContextError> {
    let digest = canonical_set_digest(members);
    if let Some(existing) = get_set_by_digest(tx, entity_id, &digest).await? {
        return Ok(existing);
    }

    // Resolve each member to row ids inside this entity.
    let mut resolved: Vec<(DimensionDefinition, DimensionValue)> =
        Vec::with_capacity(members.len());
    for m in members {
        let dim = get_dimension_by_code(tx, entity_id, &m.dimension_code)
            .await?
            .ok_or_else(|| ContextError::not_found("dimension_definitions", &m.dimension_code))?;
        let val = get_value_by_code(tx, dim.id, &m.value_code)
            .await?
            .ok_or_else(|| ContextError::not_found("dimension_values", &m.value_code))?;
        verify_member(&dim, &val, entity_id)?;
        resolved.push((dim, val));
    }

    tx.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "INSERT INTO dimension_sets (entity_id, digest, member_count) \
         VALUES ($1::uuid, $2, $3)",
        [
            entity_id.to_string().into(),
            digest.clone().into(),
            (resolved.len() as i32).into(),
        ],
    ))
    .await?;
    let set = get_set_by_digest(tx, entity_id, &digest)
        .await?
        .ok_or_else(|| ContextError::retryable("set_insert_readback"))?;

    for (dim, val) in &resolved {
        tx.execute(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "INSERT INTO dimension_set_members \
             (set_id, dimension_id, value_id, dimension_code, value_code, label_snapshot) \
             VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5, $6)",
            [
                set.id.to_string().into(),
                dim.id.to_string().into(),
                val.id.to_string().into(),
                dim.code.clone().into(),
                val.code.clone().into(),
                val.label.clone().into(),
            ],
        ))
        .await?;
    }
    Ok(set)
}

/// The membership invariant — `dimension.entity_id == value.entity_id ==
/// set.entity_id` (the composite FKs enforce it at the DB level too).
pub fn verify_member(
    dim: &DimensionDefinition,
    val: &DimensionValue,
    entity_id: Uuid,
) -> Result<(), ContextError> {
    if dim.entity_id != entity_id || val.entity_id != entity_id || val.dimension_id != dim.id {
        return Err(ContextError::retryable("dimension_ownership_violation"));
    }
    Ok(())
}

/// List a set's members (sorted for deterministic rendering).
pub async fn set_members(
    tx: &DatabaseTransaction,
    set_id: Uuid,
) -> Result<Vec<DimensionSetMember>, ContextError> {
    let rows = tx
        .query_all(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT set_id::text, dimension_id::text, value_id::text, \
             dimension_code, value_code, label_snapshot \
             FROM dimension_set_members WHERE set_id = $1::uuid \
             ORDER BY dimension_code, value_code",
            [set_id.to_string().into()],
        ))
        .await?;
    rows.iter().map(row_to_member).collect()
}

// ---------------------------------------------------------------------------
// lookups + row decoding
// ---------------------------------------------------------------------------

async fn get_dimension(
    tx: &DatabaseTransaction,
    id: Uuid,
) -> Result<Option<DimensionDefinition>, ContextError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT id::text, entity_id::text, code, name, version \
             FROM dimension_definitions WHERE id = $1::uuid",
            [id.to_string().into()],
        ))
        .await?;
    row.map(|r| row_to_definition(&r)).transpose()
}

async fn get_dimension_by_code(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    code: &str,
) -> Result<Option<DimensionDefinition>, ContextError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT id::text, entity_id::text, code, name, version \
             FROM dimension_definitions WHERE entity_id = $1::uuid AND code = $2",
            [entity_id.to_string().into(), code.into()],
        ))
        .await?;
    row.map(|r| row_to_definition(&r)).transpose()
}

async fn get_value_by_code(
    tx: &DatabaseTransaction,
    dimension_id: Uuid,
    code: &str,
) -> Result<Option<DimensionValue>, ContextError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT id::text, entity_id::text, dimension_id::text, code, label, version \
             FROM dimension_values WHERE dimension_id = $1::uuid AND code = $2",
            [dimension_id.to_string().into(), code.into()],
        ))
        .await?;
    row.map(|r| row_to_value(&r)).transpose()
}

async fn get_set_by_digest(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    digest: &str,
) -> Result<Option<DimensionSet>, ContextError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT id::text, entity_id::text, digest, member_count, version \
             FROM dimension_sets WHERE entity_id = $1::uuid AND digest = $2",
            [entity_id.to_string().into(), digest.into()],
        ))
        .await?;
    row.map(|r| row_to_set(&r)).transpose()
}

fn uuid(row: &sea_orm::QueryResult, col: &str) -> Result<Uuid, ContextError> {
    let s: String = row.try_get("", col).map_err(ContextError::from)?;
    Uuid::parse_str(&s).map_err(|_| ContextError::retryable("uuid_decode"))
}

fn row_to_definition(row: &sea_orm::QueryResult) -> Result<DimensionDefinition, ContextError> {
    Ok(DimensionDefinition {
        id: uuid(row, "id")?,
        entity_id: uuid(row, "entity_id")?,
        code: row.try_get("", "code").map_err(ContextError::from)?,
        name: row.try_get("", "name").map_err(ContextError::from)?,
        version: row.try_get("", "version").map_err(ContextError::from)?,
    })
}

fn row_to_value(row: &sea_orm::QueryResult) -> Result<DimensionValue, ContextError> {
    Ok(DimensionValue {
        id: uuid(row, "id")?,
        entity_id: uuid(row, "entity_id")?,
        dimension_id: uuid(row, "dimension_id")?,
        code: row.try_get("", "code").map_err(ContextError::from)?,
        label: row.try_get("", "label").map_err(ContextError::from)?,
        version: row.try_get("", "version").map_err(ContextError::from)?,
    })
}

fn row_to_set(row: &sea_orm::QueryResult) -> Result<DimensionSet, ContextError> {
    Ok(DimensionSet {
        id: uuid(row, "id")?,
        entity_id: uuid(row, "entity_id")?,
        digest: row.try_get("", "digest").map_err(ContextError::from)?,
        member_count: row
            .try_get("", "member_count")
            .map_err(ContextError::from)?,
        version: row.try_get("", "version").map_err(ContextError::from)?,
    })
}

fn row_to_member(row: &sea_orm::QueryResult) -> Result<DimensionSetMember, ContextError> {
    Ok(DimensionSetMember {
        set_id: uuid(row, "set_id")?,
        dimension_id: uuid(row, "dimension_id")?,
        value_id: uuid(row, "value_id")?,
        dimension_code: row
            .try_get("", "dimension_code")
            .map_err(ContextError::from)?,
        value_code: row.try_get("", "value_code").map_err(ContextError::from)?,
        label_snapshot: row
            .try_get("", "label_snapshot")
            .map_err(ContextError::from)?,
    })
}
