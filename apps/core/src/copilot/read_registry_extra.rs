//! Hand-wired registry reads: REST reads whose handler the generator cannot lift.
//!
//! Today that is one read, `commercial.preview_party_import`. Its REST handler
//! (`api/v2/suite/reads.rs`) is a POST that parses a JSON body before it opens the
//! read transaction, so it is not the closure shape the generator copies. The
//! body below calls the same service function the handler calls, behind the same
//! capability check, inside the same transaction the registry opens for every
//! `tx` read (`read_registry::run_tx`: REPEATABLE READ, READ ONLY, binding
//! verified).
//!
//! The dispatch functions have the signatures of the generated `plain` / `in_tx`
//! so `read_registry` can try this table after the generated one.

use std::future::Future;
use std::pin::Pin;

use sea_orm::DatabaseTransaction;
use serde_json::{json, Value};

use super::{ReadParam, ReadSpec};
use crate::api::v2::wire::{ApiErr, ReadCtx};

type BoxFut<'c> = Pin<Box<dyn Future<Output = Result<Value, ApiErr>> + Send + 'c>>;

fn boxed<'c, F>(f: F) -> BoxFut<'c>
where
    F: Future<Output = Result<Value, ApiErr>> + Send + 'c,
{
    Box::pin(f)
}

/// The hand-wired reads and their parameters.
pub static READS: &[ReadSpec] = &[ReadSpec {
    name: "commercial.preview_party_import",
    params: &[ReadParam {
        name: "rows",
        kind: "json",
        required: true,
    }],
}];

/// The hand-wired reads that run inside the pinned read-only transaction.
pub static TX_READS: &[&str] = &["commercial.preview_party_import"];

/// Hand-wired reads that need no transaction (none today).
pub fn plain<'c>(_name: &str, _r: &'c ReadCtx<'c>) -> Option<BoxFut<'c>> {
    None
}

/// Hand-wired reads that run in the caller's read transaction.
pub fn in_tx<'c>(
    name: &str,
    r: &'c ReadCtx<'c>,
    tx: &'c DatabaseTransaction,
) -> Option<BoxFut<'c>> {
    match name {
        "commercial.preview_party_import" => {
            Some(boxed(async move { preview_party_import(r, tx).await }))
        }
        _ => None,
    }
}

/// At least one of `PARTY_READ` / `PARTY_WRITE` (the suite lane's `need_any`).
fn need_party_read(r: &ReadCtx<'_>) -> Result<(), ApiErr> {
    use crate::finance::authorization::capability as cap;
    let caps: [&str; 2] = [cap::PARTY_READ, cap::PARTY_WRITE];
    if caps.iter().any(|c| r.ctx.has_capability(c)) {
        return Ok(());
    }
    Err(ApiErr::new(
        "FORBIDDEN",
        format!("capability:{}", caps.join("|")),
        "request the missing capability",
    ))
}

/// `commercial/preview_party_import` — classify the rows of a CSV import
/// WITHOUT writing: `create`, `update` (with the fields that would change),
/// `duplicate` or `invalid`. `rows` is the array of parsed rows (or the REST
/// body `{"rows": [...]}`), as a JSON value or a JSON string.
async fn preview_party_import<'c>(
    r: &'c ReadCtx<'c>,
    tx: &'c DatabaseTransaction,
) -> Result<Value, ApiErr> {
    use crate::finance::commercial::master_data::import::{self, ImportRow, MAX_ROWS};

    // parse exactly as the REST handler does (before the capability check)
    let raw: Value = match r.query.get("rows") {
        Some(Value::String(text)) => serde_json::from_str::<Value>(text)
            .map_err(|_| ApiErr::invalid_field("rows", "expected_json"))?,
        Some(other) => other.clone(),
        None => return Err(ApiErr::invalid_field("rows", "missing_required")),
    };
    let entries: &Vec<Value> = match &raw {
        Value::Array(list) => list,
        Value::Object(object) => object
            .get("rows")
            .and_then(Value::as_array)
            .ok_or_else(|| ApiErr::invalid_field("rows", "expected_array"))?,
        _ => return Err(ApiErr::invalid_field("rows", "expected_array")),
    };
    if entries.is_empty() || entries.len() > MAX_ROWS {
        return Err(ApiErr::invalid_field("rows", "batch_size"));
    }
    let rows: Vec<ImportRow> = entries
        .iter()
        .map(ImportRow::from_json)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| ApiErr::invalid_field("rows", e))?;

    need_party_read(r)?;
    let items = import::preview(tx, r.entity(), &rows).await?;
    let count = |action: &str| items.iter().filter(|i| i.action == action).count();
    Ok(json!({
        "items": items.iter().map(import::PreviewItem::to_json).collect::<Vec<_>>(),
        "counts": {
            "create": count("create"),
            "update": count("update"),
            "duplicate": count("duplicate"),
            "invalid": count("invalid"),
        },
    }))
}
