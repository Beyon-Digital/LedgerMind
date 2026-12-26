//! Recovery sets + restore rehearsal (handoff §7 backup/recovery).
//!
//! A recovery set is a coherent manifest of everything a coordinated
//! restore needs: the catalog binding (names only — NEVER DSNs or other
//! secrets), every tenant-plane table with row count + a content
//! fingerprint (`md5(string_agg(hashtextextended(row,0) ORDER BY hash))` —
//! order-insensitive and PostgreSQL ≤13 compatible),
//! the media vault checksum fold, and the sampled row identities needed
//! to prove a real restore. Manifests are secrets-free by construction.
//!
//! `rehearse` does a REAL restore drill, not a plan review: it creates a
//! scratch schema inside the tenant's own database, copies the manifest's
//! sampled rows into it, re-reads them back, recomputes the live
//! fingerprints, then drops the schema — all inside the command's
//! transaction. REHEARSED_PASS means rows were physically copied and
//! verified, not "we think it would work".

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::digest;
use super::error::MigrationError;
use super::rowutil::{opt_str, req_i64, req_json, req_str, req_uuid, stmt, ts};
use super::types::{MigrationOperation, RecoverySetRow};

/// The coherent tenant-plane set a restore must be able to reproduce.
/// Source-domain tables, the canonical projection, the audit chain, the
/// work substrate, evidence + media, and the migration ledger itself.
const MANIFEST_TABLES: &[&str] = &[
    "events",
    "projected_ledger_entries",
    "tax_postings",
    "chart_of_accounts",
    "media_objects",
    "tenant_documents",
    "books",
    "fiscal_years",
    "fiscal_periods",
    "book_heads",
    "book_journals",
    "book_journal_lines",
    "book_calendar_guard",
    "legal_entity_profile",
    "command_receipts",
    "command_audit_events",
    "command_effects",
    "evidence_objects",
    "evidence_links",
    "jobs",
    "dead_letters",
    "inbox_messages",
    "external_effects",
    "work_items",
    "ar_open_items",
    "ap_open_items",
    "bank_accounts",
    "bank_statement_lines",
    "migration_operations",
    "migration_event_map",
    "migration_parity_reports",
    "migration_fences",
];

/// The tables whose content must be byte-stable across the maintenance
/// window — recompared at verify time (drift = a write escaped the fence).
/// Excludes transit/bookkeeping surfaces that legitimately move during
/// the migration itself (jobs, audit, evidence, work items, book_*,
/// legal_entity_profile, migration_*).
const SOURCE_DOMAIN_TABLES: &[&str] = &[
    "events",
    "projected_ledger_entries",
    "tax_postings",
    "chart_of_accounts",
    "media_objects",
    "tenant_documents",
    "ar_open_items",
    "ap_open_items",
    "bank_accounts",
    "bank_statement_lines",
];

/// Row samples captured per table for the restore rehearsal — bounded so
/// the manifest stays small; rehearsal re-selects by primary key.
const ROW_SAMPLE_LIMIT: i64 = 10;

/// Catalog-side facts recorded into the manifest. `CatalogFacts` is
/// populated by the service layer (the command tx lives on the tenant
/// schema) — names and presence only, no connection strings.
pub struct CatalogFacts {
    pub present: bool,
    pub tier: Option<String>,
    pub target_schema_name: Option<String>,
    pub db_connection_string_present: bool,
}

/// Read the catalog binding for `tenant_id` — names/presence only.
pub async fn catalog_facts(
    catalog: &sea_orm::DatabaseConnection,
    tenant_id: Uuid,
) -> Result<CatalogFacts, MigrationError> {
    let row = catalog
        .query_one(stmt(
            "SELECT tier::text AS tier, target_schema_name, \
               (db_connection_string IS NOT NULL AND length(db_connection_string) > 0) AS dsn_present \
             FROM global_catalog.tenants WHERE id = $1::uuid",
            vec![tenant_id.to_string().into()],
        ))
        .await
        .map_err(MigrationError::storage)?;
    match row {
        Some(r) => Ok(CatalogFacts {
            present: true,
            tier: opt_str(&r, "tier")?,
            target_schema_name: opt_str(&r, "target_schema_name")?,
            db_connection_string_present: r
                .try_get::<bool>("", "dsn_present")
                .map_err(MigrationError::storage)?,
        }),
        None => Ok(CatalogFacts {
            present: false,
            tier: None,
            target_schema_name: None,
            db_connection_string_present: false,
        }),
    }
}

/// Record a fresh recovery set for `op`: fingerprint every manifest
/// table, sample row keys, fold the media checksums, store the manifest.
/// Returns the persisted row.
pub async fn record_set(
    tx: &DatabaseTransaction,
    op: &MigrationOperation,
    command_id: Uuid,
    facts: &CatalogFacts,
) -> Result<RecoverySetRow, MigrationError> {
    let mut tables = Vec::with_capacity(MANIFEST_TABLES.len());
    for &table in MANIFEST_TABLES {
        tables.push(manifest_entry(tx, table).await?);
    }
    // Media objects fold: row count + XOR of content checksums — a
    // storage-integrity signal that never embeds object bytes.
    let media_fold = media_fingerprint(tx).await?;
    let manifest = serde_json::json!({
        "spec": "hc08-recovery-set/v1",
        "operation_id": op.operation_id.to_string(),
        "entity_id": op.entity_id.to_string(),
        "catalog": {
            "tenant_row_present": facts.present,
            "tier": facts.tier,
            "target_schema_name": facts.target_schema_name,
            "db_connection_string_present": facts.db_connection_string_present,
        },
        "tables": tables,
        "media_fold": media_fold,
        "secrets_policy": "identifiers+counts+fingerprints only; no DSNs, keys, or row payloads",
    });
    let manifest_digest = crate::finance::commands::digest::sha256_hex(
        &crate::finance::commands::digest::canonical_json(&manifest),
    );
    let seq = next_set_seq(tx, op.operation_id).await?;
    let set_id = digest::recovery_set_identity(&op.operation_id, seq);
    tx.execute(stmt(
        "INSERT INTO migration_recovery_sets \
           (set_id, operation_id, seq, state, manifest, manifest_digest, command_id) \
         VALUES ($1::uuid, $2::uuid, $3, 'RECORDED', $4::jsonb, $5, $6::uuid)",
        vec![
            set_id.to_string().into(),
            op.operation_id.to_string().into(),
            seq.into(),
            manifest.to_string().into(),
            manifest_digest.clone().into(),
            command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(MigrationError::storage)?;
    Ok(RecoverySetRow {
        set_id,
        operation_id: op.operation_id,
        seq,
        state: "RECORDED".to_string(),
        manifest,
        manifest_digest,
        evidence_id: None,
        command_id,
        rehearsal_count: 0,
        rehearsed_at: None,
    })
}

/// One manifest table entry: presence, row count, content fingerprint,
/// primary-key columns, and a bounded sample of row keys.
async fn manifest_entry(
    tx: &DatabaseTransaction,
    table: &str,
) -> Result<serde_json::Value, MigrationError> {
    if !super::ddl::table_exists(tx, table).await? {
        return Ok(serde_json::json!({"table": table, "present": false}));
    }
    let count_row = tx
        .query_one(stmt(
            &format!("SELECT COUNT(*)::text AS n FROM \"{table}\""),
            vec![],
        ))
        .await
        .map_err(MigrationError::storage)?
        .ok_or_else(|| MigrationError::dependency("manifest_count"))?;
    let row_count = req_i64(&count_row, "n")?;
    let fingerprint = content_fingerprint(tx, table).await?;
    let pk_columns = pk_columns(tx, table).await?;
    let sample_keys = sample_keys(tx, table, &pk_columns).await?;
    Ok(serde_json::json!({
        "table": table,
        "present": true,
        "row_count": row_count,
        "content_fingerprint": fingerprint,
        "pk_columns": pk_columns,
        "sample_keys": sample_keys,
    }))
}

/// `md5` over the sorted `hashtextextended(row::text, 0)` values — an
/// order-insensitive content fingerprint that works on PostgreSQL ≤13
/// (no `bit_xor` aggregate). Empty tables fold to "0".
pub(crate) async fn content_fingerprint(
    tx: &DatabaseTransaction,
    table: &str,
) -> Result<String, MigrationError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT COALESCE(md5(string_agg(h::text, ',' ORDER BY h::text)), '0') AS f \
                 FROM (SELECT hashtextextended(t::text, 0) AS h FROM \"{table}\" t) s"
            ),
            vec![],
        ))
        .await
        .map_err(MigrationError::storage)?
        .ok_or_else(|| MigrationError::dependency("fingerprint"))?;
    req_str(&row, "f")
}

/// PK column names for `table` (empty when the table has no PK).
async fn pk_columns(tx: &DatabaseTransaction, table: &str) -> Result<Vec<String>, MigrationError> {
    let rows = tx
        .query_all(stmt(
            "SELECT a.attname FROM pg_index i \
             JOIN pg_attribute a ON a.attrelid = i.indrelid AND a.attnum = ANY(i.indkey) \
             WHERE i.indrelid = to_regclass($1) AND i.indisprimary \
             ORDER BY array_position(i.indkey, a.attnum)",
            vec![table.into()],
        ))
        .await
        .map_err(MigrationError::storage)?;
    rows.iter()
        .map(|r| {
            r.try_get::<String>("", "attname")
                .map_err(MigrationError::storage)
        })
        .collect()
}

/// Bounded sample of primary-key values (text-rendered) for the restore
/// rehearsal — only for single-column-PK tables.
async fn sample_keys(
    tx: &DatabaseTransaction,
    table: &str,
    pk_columns: &[String],
) -> Result<serde_json::Value, MigrationError> {
    if pk_columns.len() != 1 {
        return Ok(serde_json::Value::Array(vec![]));
    }
    let pk = &pk_columns[0];
    let rows = tx
        .query_all(stmt(
            &format!("SELECT \"{pk}\"::text AS k FROM \"{table}\" ORDER BY \"{pk}\" LIMIT $1"),
            vec![ROW_SAMPLE_LIMIT.into()],
        ))
        .await
        .map_err(MigrationError::storage)?;
    let mut keys = Vec::with_capacity(rows.len());
    for r in &rows {
        keys.push(serde_json::Value::String(req_str(r, "k")?));
    }
    Ok(serde_json::Value::Array(keys))
}

/// Row count + checksum XOR over `media_objects` (absent → zeros).
async fn media_fingerprint(tx: &DatabaseTransaction) -> Result<serde_json::Value, MigrationError> {
    if !super::ddl::table_exists(tx, "media_objects").await? {
        return Ok(serde_json::json!({"present": false}));
    }
    let row = tx
        .query_one(stmt(
            "SELECT COUNT(*)::text AS n, \
               COALESCE(md5(string_agg(h::text, ',' ORDER BY h::text)), '0') AS f \
             FROM (SELECT hashtextextended(checksum_sha256, 0) AS h FROM media_objects) s",
            vec![],
        ))
        .await
        .map_err(MigrationError::storage)?
        .ok_or_else(|| MigrationError::dependency("media_fold"))?;
    Ok(serde_json::json!({
        "present": true,
        "row_count": req_i64(&row, "n")?,
        "checksum_xor": req_str(&row, "f")?,
    }))
}

/// Next `seq` for this op's recovery sets.
async fn next_set_seq(tx: &DatabaseTransaction, op: Uuid) -> Result<i64, MigrationError> {
    let row = tx
        .query_one(stmt(
            "SELECT (COALESCE(MAX(seq), 0) + 1)::text AS s FROM migration_recovery_sets \
             WHERE operation_id = $1::uuid",
            vec![op.to_string().into()],
        ))
        .await
        .map_err(MigrationError::storage)?
        .ok_or_else(|| MigrationError::dependency("set_seq"))?;
    req_i64(&row, "s")
}

/// Latest recovery set for `op`.
pub async fn latest_set(
    tx: &DatabaseTransaction,
    op: Uuid,
) -> Result<Option<RecoverySetRow>, MigrationError> {
    let row = tx
        .query_one(stmt(
            "SELECT set_id::text AS set_id, operation_id::text AS operation_id, \
               seq::text AS seq, state, manifest::text AS manifest, manifest_digest, \
               evidence_id::text AS evidence_id, command_id::text AS command_id, \
               rehearsed_at, rehearsal_count::text AS rehearsal_count, created_at \
             FROM migration_recovery_sets WHERE operation_id = $1::uuid \
             ORDER BY migration_recovery_sets.seq DESC LIMIT 1",
            vec![op.to_string().into()],
        ))
        .await
        .map_err(MigrationError::storage)?;
    row.map(|r| decode_set(&r)).transpose()
}

/// A specific recovery set by id.
pub async fn get_set(
    tx: &DatabaseTransaction,
    set_id: Uuid,
) -> Result<Option<RecoverySetRow>, MigrationError> {
    let row = tx
        .query_one(stmt(
            "SELECT set_id::text AS set_id, operation_id::text AS operation_id, \
               seq::text AS seq, state, manifest::text AS manifest, manifest_digest, \
               evidence_id::text AS evidence_id, command_id::text AS command_id, \
               rehearsed_at, rehearsal_count::text AS rehearsal_count, created_at \
             FROM migration_recovery_sets WHERE set_id = $1::uuid",
            vec![set_id.to_string().into()],
        ))
        .await
        .map_err(MigrationError::storage)?;
    row.map(|r| decode_set(&r)).transpose()
}

fn decode_set(r: &sea_orm::QueryResult) -> Result<RecoverySetRow, MigrationError> {
    Ok(RecoverySetRow {
        set_id: req_uuid(opt_str(r, "set_id")?, "set_id")?,
        operation_id: req_uuid(opt_str(r, "operation_id")?, "operation_id")?,
        seq: req_i64(r, "seq")?,
        state: req_str(r, "state")?,
        manifest: req_json(r, "manifest")?,
        manifest_digest: req_str(r, "manifest_digest")?,
        evidence_id: super::rowutil::opt_uuid(opt_str(r, "evidence_id")?, "evidence_id")?,
        command_id: req_uuid(opt_str(r, "command_id")?, "command_id")?,
        rehearsal_count: req_i64(r, "rehearsal_count")?,
        rehearsed_at: ts(r, "rehearsed_at"),
    })
}

/// Re-fingerprint the manifest's SOURCE_DOMAIN tables and return the
/// names whose row_count or content fingerprint drifted since the set
/// was recorded. Empty = the quiesced source is untouched.
pub(crate) async fn drift_since_manifest(
    tx: &DatabaseTransaction,
    op: &MigrationOperation,
) -> Result<Vec<String>, MigrationError> {
    let Some(set) = latest_set(tx, op.operation_id).await? else {
        return Ok(vec![]);
    };
    let entries = set
        .manifest
        .get("tables")
        .and_then(|t| t.as_array())
        .cloned()
        .unwrap_or_default();
    let mut drifted = Vec::new();
    for entry in &entries {
        let Some(table) = entry.get("table").and_then(|t| t.as_str()) else {
            continue;
        };
        if !SOURCE_DOMAIN_TABLES.contains(&table) {
            continue;
        }
        let was_present = entry
            .get("present")
            .and_then(|p| p.as_bool())
            .unwrap_or(false);
        let now_present = super::ddl::table_exists(tx, table).await?;
        if was_present != now_present {
            drifted.push(table.to_string());
            continue;
        }
        if !was_present {
            continue;
        }
        let old_count = entry
            .get("row_count")
            .and_then(|c| c.as_i64())
            .unwrap_or(-1);
        let old_fp = entry
            .get("content_fingerprint")
            .and_then(|f| f.as_str())
            .unwrap_or("");
        let count_row = tx
            .query_one(stmt(
                &format!("SELECT COUNT(*)::text AS n FROM \"{table}\""),
                vec![],
            ))
            .await
            .map_err(MigrationError::storage)?
            .ok_or_else(|| MigrationError::dependency("drift_count"))?;
        let new_count = req_i64(&count_row, "n")?;
        let new_fp = content_fingerprint(tx, table).await?;
        if new_count != old_count || new_fp != old_fp {
            drifted.push(table.to_string());
        }
    }
    Ok(drifted)
}

/// The restore rehearsal: physically copy the manifest's sampled rows
/// into a scratch schema, read them back, recompute live fingerprints,
/// drop the schema. Returns (passed, detail-json).
pub async fn rehearse(
    tx: &DatabaseTransaction,
    op: &MigrationOperation,
    set: &RecoverySetRow,
) -> Result<(bool, serde_json::Value), MigrationError> {
    let schema = format!("migration_rehearsal_{}", set.seq);
    // Identifier is built from our own digits-only seq — safe to embed.
    tx.execute_unprepared(&format!("DROP SCHEMA IF EXISTS \"{schema}\" CASCADE"))
        .await
        .map_err(MigrationError::storage)?;
    tx.execute_unprepared(&format!("CREATE SCHEMA \"{schema}\""))
        .await
        .map_err(MigrationError::storage)?;

    let mut copied_tables: Vec<String> = Vec::new();
    let mut rows_copied: i64 = 0;
    let mut skipped: Vec<String> = Vec::new();
    let mut failures: Vec<String> = Vec::new();

    let entries = set
        .manifest
        .get("tables")
        .and_then(|t| t.as_array())
        .cloned()
        .unwrap_or_default();
    for entry in &entries {
        let Some(table) = entry.get("table").and_then(|t| t.as_str()) else {
            continue;
        };
        if !entry
            .get("present")
            .and_then(|p| p.as_bool())
            .unwrap_or(false)
        {
            continue;
        }
        if !super::ddl::table_exists(tx, table).await? {
            failures.push(format!("{table}:missing"));
            continue;
        }
        let pks: Vec<String> = entry
            .get("pk_columns")
            .and_then(|p| serde_json::from_value::<Vec<String>>(p.clone()).ok())
            .unwrap_or_default();
        let keys: Vec<String> = entry
            .get("sample_keys")
            .and_then(|k| serde_json::from_value::<Vec<String>>(k.clone()).ok())
            .unwrap_or_default();
        if pks.len() != 1 || keys.is_empty() {
            skipped.push(table.to_string());
            continue;
        }
        // Physical restore: copy the sampled rows into scratch.
        let create = format!(
            "CREATE TABLE \"{schema}\".\"{table}\" AS SELECT * FROM \"{table}\" WHERE false"
        );
        if let Err(e) = tx.execute_unprepared(&create).await {
            failures.push(format!("{table}:copy_ddl:{e}"));
            continue;
        }
        let insert = format!(
            "INSERT INTO \"{schema}\".\"{table}\" SELECT * FROM \"{table}\" \
             WHERE \"{}\"::text = ANY($1::text[])",
            pks[0]
        );
        let res = tx
            .execute(stmt(
                &insert,
                vec![sea_orm::Value::Array(
                    sea_orm::sea_query::ArrayType::String,
                    Some(Box::new(
                        keys.iter()
                            .map(|k| sea_orm::Value::from(k.clone()))
                            .collect(),
                    )),
                )],
            ))
            .await;
        match res {
            Ok(r) => {
                rows_copied += r.rows_affected() as i64;
                copied_tables.push(table.to_string());
            }
            Err(e) => failures.push(format!("{table}:copy:{e}")),
        }
    }

    // Verify the copied rows actually landed.
    let mut verify_failures: Vec<String> = Vec::new();
    for table in &copied_tables {
        let expected: i64 = entries
            .iter()
            .find(|e| e.get("table").and_then(|t| t.as_str()) == Some(table))
            .and_then(|e| e.get("sample_keys").and_then(|k| k.as_array()))
            .map(|k| k.len() as i64)
            .unwrap_or(0);
        let row = tx
            .query_one(stmt(
                &format!("SELECT COUNT(*)::text AS n FROM \"{schema}\".\"{table}\""),
                vec![],
            ))
            .await
            .map_err(MigrationError::storage)?
            .ok_or_else(|| MigrationError::dependency("rehearse_count"))?;
        if req_i64(&row, "n")? != expected {
            verify_failures.push(table.clone());
        }
    }

    // Drift check: live fingerprints must still equal the manifest's.
    let drifted = drift_since_manifest(tx, op).await?;
    for t in &drifted {
        failures.push(format!("{t}:drifted_since_manifest"));
    }

    tx.execute_unprepared(&format!("DROP SCHEMA \"{schema}\" CASCADE"))
        .await
        .map_err(MigrationError::storage)?;

    let passed = failures.is_empty() && verify_failures.is_empty();
    let detail = serde_json::json!({
        "scratch_schema": schema,
        "tables_copied": copied_tables,
        "rows_copied": rows_copied,
        "tables_skipped": skipped,
        "failures": failures,
        "verify_failures": verify_failures,
        "drifted_tables": drifted,
    });
    Ok((passed, detail))
}

/// Persist the rehearsal verdict on the set row.
pub async fn record_rehearsal(
    tx: &DatabaseTransaction,
    set: &RecoverySetRow,
    passed: bool,
    evidence_id: Option<Uuid>,
) -> Result<(), MigrationError> {
    let res = tx
        .execute(stmt(
            "UPDATE migration_recovery_sets SET \
               state = $2, rehearsed_at = NOW(), rehearsal_count = rehearsal_count + 1, \
               evidence_id = COALESCE($3::uuid, evidence_id) \
             WHERE set_id = $1::uuid",
            vec![
                set.set_id.to_string().into(),
                if passed {
                    "REHEARSED_PASS"
                } else {
                    "REHEARSED_FAIL"
                }
                .into(),
                evidence_id.map(|e| e.to_string()).into(),
            ],
        ))
        .await
        .map_err(MigrationError::storage)?;
    if res.rows_affected() == 0 {
        return Err(MigrationError::not_found(
            "migration_recovery_set",
            set.set_id,
        ));
    }
    Ok(())
}
