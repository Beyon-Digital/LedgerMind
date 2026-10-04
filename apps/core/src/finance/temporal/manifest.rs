//! Snapshot manifests — the commit-aware record every temporal report
//! can pin to (§15.2). A manifest is content-addressed: its id derives
//! from the canonical facts, so re-capturing an identical picture
//! dedupes to the stored row and a drifted picture gets a new identity.
//!
//! Assembly happens inside the caller's `REPEATABLE READ` snapshot so
//! heads, book metadata, and the entity profile share one instant.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use super::digest;
use super::error::TemporalError;
use super::rowutil::{opt_str, req_str, req_uuid, stmt};
use super::types::{ManifestBook, RecordedCutoff, SnapshotManifest, SPEC_VERSION};

/// The projection contract versions this lane folds under — recorded on
/// every manifest so a report can be replayed against the same reader.
pub const POSTING_PROJECTION_VERSION: &str = "posting/v1";

/// All ACTIVE books of the entity (id-sorted — manifests are
/// order-stable).
pub async fn book_set(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    wanted: Option<Uuid>,
) -> Result<Vec<ManifestBook>, TemporalError> {
    let rows = tx
        .query_all(stmt(
            "SELECT id::text, code, kind, lifecycle, version::text \
             FROM books WHERE entity_id = $1::uuid AND lifecycle = 'ACTIVE' \
             ORDER BY id",
            vec![entity_id.to_string().into()],
        ))
        .await?;
    let mut books = Vec::new();
    for r in &rows {
        let version: i64 = req_str(r, "version")?
            .parse()
            .map_err(|_| TemporalError::dependency("book_version_decode"))?;
        books.push(ManifestBook {
            book_id: req_uuid(r, "id")?,
            code: req_str(r, "code")?,
            kind: req_str(r, "kind")?,
            lifecycle: req_str(r, "lifecycle")?,
            version,
        });
    }
    if let Some(b) = wanted {
        books.retain(|m| m.book_id == b);
    }
    Ok(books)
}

/// Entity profile versions — the policy set the picture was folded under.
pub async fn policy_versions(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
) -> Result<Value, TemporalError> {
    let row = tx
        .query_one(stmt(
            "SELECT functional_currency, profile_version, country_pack_version, \
                    version::text AS v \
             FROM legal_entity_profile WHERE entity_id = $1::uuid",
            vec![entity_id.to_string().into()],
        ))
        .await?
        .ok_or_else(|| TemporalError::not_found("legal_entity_profile", entity_id))?;
    let version: i64 = req_str(&row, "v")?
        .parse()
        .map_err(|_| TemporalError::dependency("profile_version_decode"))?;
    Ok(json!({
        "functional_currency": req_str(&row, "functional_currency")?,
        "profile_version": req_str(&row, "profile_version")?,
        "country_pack_version": req_str(&row, "country_pack_version")?,
        "entity_version": version,
    }))
}

/// Distinct transaction currencies visible on journal lines in scope.
pub async fn currencies(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    book_ids: &[Uuid],
) -> Result<Vec<String>, TemporalError> {
    let binds: Vec<sea_orm::Value> = std::iter::once(entity_id.to_string().into())
        .chain(book_ids.iter().map(|b| b.to_string().into()))
        .collect();
    let book_placeholders: Vec<String> = (0..book_ids.len())
        .map(|i| format!("${}::uuid", i + 2))
        .collect();
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT DISTINCT l.currency FROM book_journal_lines l \
                 JOIN book_journals j ON j.id = l.journal_id \
                 WHERE j.entity_id = $1::uuid AND l.book_id IN ({}) \
                 ORDER BY l.currency",
                book_placeholders.join(",")
            ),
            binds,
        ))
        .await?;
    let mut out = Vec::new();
    for r in &rows {
        out.push(req_str(r, "currency")?.trim().to_string());
    }
    Ok(out)
}

/// Assemble a manifest's canonical content — everything the picture was
/// folded under. `recorded_at`/`pg_snapshot` are stored but excluded
/// from the digest (wall-clock provenance of the first capture).
pub struct Assembled {
    pub manifest: SnapshotManifest,
    /// Canonical identity input (the digest covers exactly this JSON).
    #[allow(dead_code)]
    pub content: Value,
}

#[allow(clippy::too_many_arguments)]
pub fn assemble(
    entity_id: Uuid,
    report_kind: &str,
    window_from: Option<chrono::NaiveDate>,
    accounting_cutoff: chrono::NaiveDate,
    books: Vec<ManifestBook>,
    cutoff: RecordedCutoff,
    coverage_json: Value,
    currencies: Vec<String>,
    policy_versions: Value,
) -> Result<Assembled, TemporalError> {
    let books_json: Vec<Value> = books
        .iter()
        .map(|b| {
            json!({
                "book_id": b.book_id.to_string(),
                "code": b.code,
                "kind": b.kind,
                "lifecycle": b.lifecycle,
                "version": b.version,
            })
        })
        .collect();
    let projection_versions = json!({
        "finance.posting": POSTING_PROJECTION_VERSION,
        "finance.temporal": SPEC_VERSION,
    });
    let content = json!({
        "entity_id": entity_id.to_string(),
        "report_kind": report_kind,
        "spec_version": SPEC_VERSION,
        "window_from": window_from.map(|d| d.format("%Y-%m-%d").to_string()),
        "accounting_cutoff": accounting_cutoff.format("%Y-%m-%d").to_string(),
        "recorded_heads": cutoff.heads_json(),
        "books": books_json,
        "currencies": currencies,
        "policy_versions": policy_versions,
        "projection_versions": projection_versions,
        "coverage": coverage_json,
    });
    let content_digest = digest::manifest_content_digest(&content);
    let manifest_id = digest::manifest_identity(&content_digest);
    Ok(Assembled {
        manifest: SnapshotManifest {
            manifest_id,
            entity_id,
            report_kind: report_kind.to_string(),
            spec_version: SPEC_VERSION.to_string(),
            window_from,
            accounting_cutoff,
            recorded_at: cutoff.recorded_at,
            heads: cutoff.heads,
            pg_snapshot: cutoff.pg_snapshot,
            books,
            currencies,
            policy_versions,
            projection_versions,
            coverage: coverage_json,
            content_digest,
            created_by_kind: String::new(),
            created_by_id: Uuid::nil(),
            created_at: None,
        },
        content,
    })
}

/// Insert the manifest row — `ON CONFLICT DO NOTHING` makes a repeat
/// capture of identical facts a dedupe hit, never a duplicate row.
/// Returns `true` when a new row landed.
pub async fn insert(
    tx: &DatabaseTransaction,
    m: &SnapshotManifest,
    created_by_kind: &str,
    created_by_id: Uuid,
) -> Result<bool, TemporalError> {
    let res = tx
        .execute(stmt(
            "INSERT INTO temporal_snapshot_manifests \
             (manifest_id, entity_id, report_kind, spec_version, window_from, \
              accounting_cutoff, recorded_at, recorded_heads, pg_snapshot, books, \
              currencies, policy_versions, projection_versions, coverage, \
              content_digest, created_by_kind, created_by_id) \
             VALUES ($1::uuid, $2::uuid, $3, $4, $5::date, $6::date, $7::timestamptz, \
                     $8::jsonb, $9, $10::jsonb, $11::jsonb, $12::jsonb, $13::jsonb, \
                     $14::jsonb, $15, $16, $17::uuid) \
             ON CONFLICT (manifest_id) DO NOTHING",
            vec![
                m.manifest_id.to_string().into(),
                m.entity_id.to_string().into(),
                m.report_kind.clone().into(),
                m.spec_version.clone().into(),
                m.window_from
                    .map(|d| d.format("%Y-%m-%d").to_string())
                    .into(),
                m.accounting_cutoff.format("%Y-%m-%d").to_string().into(),
                m.recorded_at.to_rfc3339().into(),
                m.heads_json().to_string().into(),
                m.pg_snapshot.clone().into(),
                books_json(&m.books).to_string().into(),
                serde_json::json!(m.currencies).to_string().into(),
                m.policy_versions.to_string().into(),
                m.projection_versions.to_string().into(),
                m.coverage.to_string().into(),
                m.content_digest.clone().into(),
                created_by_kind.to_string().into(),
                created_by_id.to_string().into(),
            ],
        ))
        .await?;
    Ok(res.rows_affected() == 1)
}

fn books_json(books: &[ManifestBook]) -> Value {
    let v: Vec<Value> = books
        .iter()
        .map(|b| {
            json!({
                "book_id": b.book_id.to_string(),
                "code": b.code,
                "kind": b.kind,
                "lifecycle": b.lifecycle,
                "version": b.version,
            })
        })
        .collect();
    Value::Array(v)
}

fn parse_books(v: &Value) -> Result<Vec<ManifestBook>, TemporalError> {
    let arr = v
        .as_array()
        .ok_or_else(|| TemporalError::dependency("manifest_books_decode"))?;
    let mut out = Vec::new();
    for b in arr {
        let book_id = b["book_id"]
            .as_str()
            .and_then(|s| Uuid::parse_str(s).ok())
            .ok_or_else(|| TemporalError::dependency("manifest_book_decode"))?;
        out.push(ManifestBook {
            book_id,
            code: b["code"].as_str().unwrap_or_default().to_string(),
            kind: b["kind"].as_str().unwrap_or_default().to_string(),
            lifecycle: b["lifecycle"].as_str().unwrap_or_default().to_string(),
            version: b["version"].as_i64().unwrap_or_default(),
        });
    }
    Ok(out)
}

fn parse_date(v: &str, field: &str) -> Result<chrono::NaiveDate, TemporalError> {
    chrono::NaiveDate::parse_from_str(v, "%Y-%m-%d")
        .map_err(|_| TemporalError::dependency(format!("{field}_decode")))
}

fn row_to_manifest(r: &sea_orm::QueryResult) -> Result<SnapshotManifest, TemporalError> {
    let heads_v: Value = serde_json::from_str(&req_str(r, "recorded_heads")?)
        .map_err(|_| TemporalError::dependency("manifest_heads_decode"))?;
    let heads = RecordedCutoff::heads_from_json(&heads_v)
        .ok_or_else(|| TemporalError::dependency("manifest_heads_decode"))?;
    let books_v: Value = serde_json::from_str(&req_str(r, "books")?)
        .map_err(|_| TemporalError::dependency("manifest_books_decode"))?;
    let books = parse_books(&books_v)?;
    let currencies_v: Value = serde_json::from_str(&req_str(r, "currencies")?)
        .map_err(|_| TemporalError::dependency("manifest_currencies_decode"))?;
    let currencies = currencies_v
        .as_array()
        .ok_or_else(|| TemporalError::dependency("manifest_currencies_decode"))?
        .iter()
        .filter_map(|c| c.as_str().map(str::to_string))
        .collect();
    Ok(SnapshotManifest {
        manifest_id: req_uuid(r, "manifest_id")?,
        entity_id: req_uuid(r, "entity_id")?,
        report_kind: req_str(r, "report_kind")?,
        spec_version: req_str(r, "spec_version")?,
        window_from: opt_str(r, "window_from")?
            .map(|d| parse_date(&d, "window_from"))
            .transpose()?,
        accounting_cutoff: parse_date(&req_str(r, "accounting_cutoff")?, "accounting_cutoff")?,
        recorded_at: r
            .try_get("", "recorded_at")
            .map_err(TemporalError::storage)?,
        heads,
        pg_snapshot: req_str(r, "pg_snapshot")?,
        books,
        currencies,
        policy_versions: serde_json::from_str(&req_str(r, "policy_versions")?)
            .map_err(|_| TemporalError::dependency("manifest_policy_decode"))?,
        projection_versions: serde_json::from_str(&req_str(r, "projection_versions")?)
            .map_err(|_| TemporalError::dependency("manifest_projection_decode"))?,
        coverage: serde_json::from_str(&req_str(r, "coverage")?)
            .map_err(|_| TemporalError::dependency("manifest_coverage_decode"))?,
        content_digest: req_str(r, "content_digest")?,
        created_by_kind: req_str(r, "created_by_kind")?,
        created_by_id: req_uuid(r, "created_by_id")?,
        created_at: r
            .try_get("", "created_at")
            .map_err(TemporalError::storage)?,
    })
}

const MANIFEST_COLS: &str = "manifest_id::text, entity_id::text, report_kind, spec_version, \
     window_from::text, accounting_cutoff::text, recorded_at, recorded_heads::text, \
     pg_snapshot, books::text, currencies::text, policy_versions::text, \
     projection_versions::text, coverage::text, content_digest, \
     created_by_kind, created_by_id::text, created_at";

/// Load one manifest row, entity-scoped — a foreign entity's manifest
/// reads as NOT_FOUND, never as a usable cutoff vector.
pub async fn load(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    manifest_id: Uuid,
) -> Result<Option<SnapshotManifest>, TemporalError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {MANIFEST_COLS} FROM temporal_snapshot_manifests \
                 WHERE manifest_id = $1::uuid AND entity_id = $2::uuid"
            ),
            vec![manifest_id.to_string().into(), entity_id.to_string().into()],
        ))
        .await?;
    row.map(|r| row_to_manifest(&r)).transpose()
}

/// Newest-first manifest page for an entity (+ optional report kind).
pub async fn list(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    report_kind: Option<&str>,
    limit: i64,
) -> Result<Vec<SnapshotManifest>, TemporalError> {
    let (cond, mut params) = match report_kind {
        Some(k) => (
            "AND report_kind = $2",
            vec![entity_id.to_string().into(), k.to_string().into()],
        ),
        None => ("", vec![entity_id.to_string().into()]),
    };
    params.push(limit.into());
    let lim_idx = params.len();
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {MANIFEST_COLS} FROM temporal_snapshot_manifests \
                 WHERE entity_id = $1::uuid {cond} \
                 ORDER BY created_at DESC, manifest_id DESC LIMIT ${lim_idx}"
            ),
            params,
        ))
        .await?;
    rows.iter().map(row_to_manifest).collect()
}

/// Render a manifest for the wire — the complete recorded picture.
pub fn to_json(m: &SnapshotManifest) -> Value {
    json!({
        "manifest_id": m.manifest_id.to_string(),
        "entity_id": m.entity_id.to_string(),
        "report_kind": m.report_kind,
        "spec_version": m.spec_version,
        "accounting_cutoff": m.accounting_cutoff.format("%Y-%m-%d").to_string(),
        "window_from": m.window_from.map(|d| d.format("%Y-%m-%d").to_string()),
        "recorded_at": m.recorded_at.to_rfc3339(),
        "recorded_heads": m.heads_json(),
        "pg_snapshot": m.pg_snapshot,
        "books": books_json(&m.books),
        "currencies": m.currencies,
        "policy_versions": m.policy_versions,
        "projection_versions": m.projection_versions,
        "coverage": m.coverage,
        "content_digest": m.content_digest,
        "created_by": {"kind": m.created_by_kind, "id": m.created_by_id.to_string()},
        "created_at": m.created_at.map(|t| t.to_rfc3339()),
    })
}
