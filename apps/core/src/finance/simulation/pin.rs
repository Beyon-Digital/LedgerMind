//! The pinned input — load an X03 `temporal_snapshot_manifests` row as
//! the typed [`SnapshotManifest`]. The temporal lane's `manifest` module
//! is private to it (its service surface is the only facade), so this
//! lane decodes the shared table's columns itself — a read, never a
//! write — and feeds the result to [`crate::finance::temporal::types`]
//! accessors (`heads`, `books`, `accounting_cutoff`, `window_from`,
//! `recorded_at`, `policy_versions`).

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use crate::finance::temporal::types::{ManifestBook, SnapshotManifest};

use super::error::SimulationError;
use super::rowutil::{opt_str, req_json, req_str, req_uuid, stmt};

/// Load the pinned manifest for `entity_id` — `None` when absent (or
/// belonging to another entity — the row filters entity_id so a foreign
/// manifest is simply not found, never leaked).
pub async fn load_pinned(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    manifest_id: Uuid,
) -> Result<Option<SnapshotManifest>, SimulationError> {
    let row = tx
        .query_one(stmt(
            "SELECT manifest_id::text AS manifest_id, entity_id::text AS entity_id, \
             report_kind, spec_version, window_from::text AS window_from, \
             accounting_cutoff::text AS accounting_cutoff, recorded_at, \
             recorded_heads::text AS recorded_heads, pg_snapshot, \
             books::text AS books, currencies::text AS currencies, \
             policy_versions::text AS policy_versions, \
             projection_versions::text AS projection_versions, \
             coverage::text AS coverage, content_digest, \
             created_by_kind, created_by_id::text AS created_by_id, \
             created_at::text AS created_at \
             FROM temporal_snapshot_manifests \
             WHERE manifest_id = $1::uuid AND entity_id = $2::uuid",
            vec![manifest_id.to_string().into(), entity_id.to_string().into()],
        ))
        .await?;
    row.map(|r| row_to_manifest(&r)).transpose()
}

fn row_to_manifest(r: &sea_orm::QueryResult) -> Result<SnapshotManifest, SimulationError> {
    let recorded_heads = req_json(r, "recorded_heads")?;
    let mut heads = BTreeMap::new();
    for h in recorded_heads
        .as_array()
        .ok_or_else(|| SimulationError::dependency("manifest_heads_shape"))?
    {
        let book_id = Uuid::parse_str(
            h["book_id"]
                .as_str()
                .ok_or_else(|| SimulationError::dependency("manifest_head_book"))?,
        )
        .map_err(|_| SimulationError::dependency("manifest_head_uuid"))?;
        let head = h["head"]
            .as_i64()
            .ok_or_else(|| SimulationError::dependency("manifest_head_value"))?;
        heads.insert(book_id, head);
    }
    let books_json = req_json(r, "books")?;
    let mut books = Vec::new();
    for b in books_json
        .as_array()
        .ok_or_else(|| SimulationError::dependency("manifest_books_shape"))?
    {
        books.push(ManifestBook {
            book_id: Uuid::parse_str(
                b["book_id"]
                    .as_str()
                    .ok_or_else(|| SimulationError::dependency("manifest_book_id"))?,
            )
            .map_err(|_| SimulationError::dependency("manifest_book_uuid"))?,
            code: b["code"].as_str().unwrap_or_default().to_string(),
            kind: b["kind"].as_str().unwrap_or_default().to_string(),
            lifecycle: b["lifecycle"].as_str().unwrap_or_default().to_string(),
            version: b["version"].as_i64().unwrap_or(0),
        });
    }
    let currencies_json = req_json(r, "currencies")?;
    let currencies: Vec<String> = currencies_json
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let window_from = opt_str(r, "window_from")?
        .map(|s| {
            chrono::NaiveDate::parse_from_str(&s, "%Y-%m-%d")
                .map_err(|_| SimulationError::dependency("manifest_window_from"))
        })
        .transpose()?;
    let accounting_cutoff = chrono::NaiveDate::parse_from_str(
        &req_str(r, "accounting_cutoff")?,
        "%Y-%m-%d",
    )
    .map_err(|_| SimulationError::dependency("manifest_cutoff"))?;
    let recorded_at: DateTime<Utc> = r
        .try_get("", "recorded_at")
        .map_err(|e| SimulationError::retryable(format!("recorded_at:{e}")))?;
    Ok(SnapshotManifest {
        manifest_id: req_uuid(r, "manifest_id")?,
        entity_id: req_uuid(r, "entity_id")?,
        report_kind: req_str(r, "report_kind")?,
        spec_version: req_str(r, "spec_version")?,
        window_from,
        accounting_cutoff,
        recorded_at,
        heads,
        pg_snapshot: req_str(r, "pg_snapshot")?,
        books,
        currencies,
        policy_versions: req_json(r, "policy_versions")?,
        projection_versions: req_json(r, "projection_versions")?,
        coverage: req_json(r, "coverage")?,
        content_digest: req_str(r, "content_digest")?,
        created_by_kind: req_str(r, "created_by_kind")?,
        created_by_id: req_uuid(r, "created_by_id")?,
        created_at: None,
    })
}
