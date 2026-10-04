//! The typed adapter into the EXISTING tax engine (§10.3): the calculator
//! loads `TaxCode` rows in-transaction and hands them to
//! [`crate::tax::compute::compute_tax`] — arithmetic is never duplicated
//! here. `get_tax_code` in `tax::service` is registry-scoped, so this
//! module provides the in-tx loader the issue path needs.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::Value;

use crate::tax::types::{TaxCode, TaxComponentSpec};

use super::error::DocumentError;
use super::rowutil;

/// Load a tax code by `code` inside the transaction — decoded into the
/// engine's typed `TaxCode` (the registry-scoped loader cannot run inside
/// a tenant tx).
pub async fn load_tax_code(
    tx: &DatabaseTransaction,
    code: &str,
) -> Result<Option<TaxCode>, DocumentError> {
    // Same column set as `tax::service`'s TAX_CODE_SELECT — in-tx variant.
    let row = tx
        .query_one(rowutil::stmt(
            "SELECT id::text AS id, code, name, jurisdiction, \
                    inclusive, components::text AS components, is_active, \
                    pack_id, pack_version, registration_id::text AS registration_id, \
                    effective_from, effective_to \
             FROM tax_codes WHERE code = $1::varchar",
            vec![code.into()],
        ))
        .await
        .map_err(DocumentError::storage)?;
    let row = match row {
        Some(r) => r,
        None => return Ok(None),
    };
    let components_raw: Option<String> = rowutil::opt_str(&row, "components")?;
    let components: Vec<TaxComponentSpec> = match components_raw {
        Some(raw) => serde_json::from_str(&raw)
            .map_err(|_| DocumentError::dependency("tax_components_decode"))?,
        None => Vec::new(),
    };
    Ok(Some(TaxCode {
        id: rowutil::opt_str(&row, "id")?,
        code: rowutil::req_str(&row, "code")?,
        name: rowutil::req_str(&row, "name")?,
        jurisdiction: rowutil::req_str(&row, "jurisdiction")?,
        inclusive: row
            .try_get::<bool>("", "inclusive")
            .map_err(DocumentError::storage)?,
        components,
        is_active: row
            .try_get::<bool>("", "is_active")
            .map_err(DocumentError::storage)?,
        pack_id: rowutil::opt_str(&row, "pack_id")?,
        pack_version: rowutil::opt_str(&row, "pack_version")?,
        registration_id: rowutil::opt_str(&row, "registration_id")?,
        effective_from: rowutil::opt_str(&row, "effective_from")?,
        effective_to: rowutil::opt_str(&row, "effective_to")?,
    }))
}

/// The components JSONB decoded for the in-tx path — the tax row stores
/// component specs as JSON; `serde_json` keeps this module serde-free on
/// the projection side.
pub fn components_from_value(v: &Value) -> Result<Vec<TaxComponentSpec>, DocumentError> {
    serde_json::from_value(v.clone())
        .map_err(|_| DocumentError::dependency("tax_components_decode"))
}
