//! Staged imports (handoff §12.1): the import record — raw source
//! bytes + pinned parser + declared mapping + evidence provenance —
//! and the staged row set the parse phase writes.
//!
//! `stage` is a claim, not a blind insert: `(entity, account,
//! source_sha256)` is the linearization point — re-staging the same
//! source resolves to the same import (`deduplicated`), never a second
//! row. `parse` normalizes content into `bank_import_rows` under the
//! pinned parser + declared mapping; malformed rows stage with
//! `parse_error` + raw content (visible, never dropped), unmapped source
//! fields land on the import record + a WorkItem. Parse writes NO bank
//! lines — commit is the separate `bank.import.commit` command.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::json;
use uuid::Uuid;

use super::accounts;
use super::digest;
use super::error::BankingError;
use super::parsers::{self, ParsedRow};
use super::rowutil::{self, opt_json, opt_str, opt_uuid, req_i32, req_i64, req_str, req_uuid};
use super::types::{
    BankImportRow, ImportSourceKind, ImportStageSpec, StagedRow, StagedRowStatus,
    MAX_CONTENT_BYTES, MAX_KEY_LEN, MAX_MAPPING_BYTES, MAX_NAME_LEN, MAX_REF_LEN,
    MAX_ROW_JSON_BYTES, MAX_TEXT_LEN,
};
use crate::finance::commands::uow::Invocation;
use crate::finance::evidence::objects;
use crate::finance::evidence::types::{
    EncryptionStatus, OriginChannel, RecordDocumentInput, RetentionClass,
};
use crate::finance::jobs;
use crate::finance::workflow::types::NewWorkItem;
use crate::finance::workflow::workitem;

/// Bounds for the unmapped-fields WorkItem payload — the import record
/// keeps the full list, the item shows a fixed-size excerpt.
const WORKITEM_FIELD_CAP: usize = 64;
const MAX_FIELD_NAME_LEN: usize = 64;

fn cols() -> String {
    format!(
        "import_id::text, entity_id::text, bank_account_id::text, \
         source_kind, source_name, source_sha256, content_bytes::text, \
         parser_name, parser_version::text, mapping::text, status, stats::text, \
         assumptions::text, unmapped_fields::text, evidence_id::text, row_version::text, \
         {}::text AS posted_by_rules",
        super::rules::store::posted_by_rules_sql(
            "bank_imports.import_id",
            "bank_imports.entity_id"
        )
    )
}

fn row_of(r: &sea_orm::QueryResult) -> Result<BankImportRow, BankingError> {
    Ok(BankImportRow {
        import_id: req_uuid(opt_str(r, "import_id")?, "import_id")?,
        entity_id: req_uuid(opt_str(r, "entity_id")?, "entity_id")?,
        bank_account_id: req_uuid(opt_str(r, "bank_account_id")?, "bank_account_id")?,
        source_kind: req_str(r, "source_kind")?,
        source_name: req_str(r, "source_name")?,
        source_sha256: req_str(r, "source_sha256")?,
        content_bytes: req_i64(r, "content_bytes")?,
        parser_name: req_str(r, "parser_name")?,
        parser_version: req_i32(r, "parser_version")?,
        mapping: opt_json(opt_str(r, "mapping")?)
            .ok_or_else(|| BankingError::dependency("mapping_decode"))?,
        status: req_str(r, "status")?,
        stats: opt_json(opt_str(r, "stats")?).unwrap_or(json!({})),
        assumptions: opt_json(opt_str(r, "assumptions")?).unwrap_or(json!([])),
        unmapped_fields: opt_json(opt_str(r, "unmapped_fields")?).unwrap_or(json!([])),
        evidence_id: opt_uuid(opt_str(r, "evidence_id")?, "evidence_id")?,
        posted_by_rules: req_i64(r, "posted_by_rules")?,
        row_version: req_i64(r, "row_version")?,
    })
}

pub async fn get_import(
    tx: &DatabaseTransaction,
    import_id: Uuid,
) -> Result<Option<BankImportRow>, BankingError> {
    let row = tx
        .query_one(rowutil::stmt(
            &format!(
                "SELECT {} FROM bank_imports WHERE import_id = $1::uuid",
                cols()
            ),
            vec![import_id.to_string().into()],
        ))
        .await
        .map_err(BankingError::storage)?;
    row.map(|r| row_of(&r)).transpose()
}

pub async fn get_import_for_update(
    tx: &DatabaseTransaction,
    import_id: Uuid,
) -> Result<Option<BankImportRow>, BankingError> {
    let row = tx
        .query_one(rowutil::stmt(
            &format!(
                "SELECT {} FROM bank_imports WHERE import_id = $1::uuid FOR UPDATE",
                cols()
            ),
            vec![import_id.to_string().into()],
        ))
        .await
        .map_err(BankingError::storage)?;
    row.map(|r| row_of(&r)).transpose()
}

/// The raw source bytes — loaded only when parsing (never echoed into a
/// command payload or receipt).
pub async fn import_content(
    tx: &DatabaseTransaction,
    import_id: Uuid,
) -> Result<Vec<u8>, BankingError> {
    let row = tx
        .query_one(rowutil::stmt(
            "SELECT content FROM bank_imports WHERE import_id = $1::uuid",
            vec![import_id.to_string().into()],
        ))
        .await
        .map_err(BankingError::storage)?
        .ok_or_else(|| BankingError::not_found("bank_import", import_id))?;
    row.try_get::<Vec<u8>>("", "content")
        .map_err(BankingError::storage)
}

fn validate_stage(spec: &ImportStageSpec) -> Result<(), BankingError> {
    if spec.content.is_empty() {
        return Err(BankingError::forbidden("content_empty"));
    }
    if spec.content.len() > MAX_CONTENT_BYTES {
        return Err(BankingError::forbidden("content_too_large"));
    }
    if spec.source_name.is_empty() || spec.source_name.len() > MAX_NAME_LEN {
        return Err(BankingError::forbidden("source_name_bounds"));
    }
    if spec.parser_name.len() > MAX_REF_LEN {
        return Err(BankingError::forbidden("parser_name_bounds"));
    }
    if !parsers::is_registered(&spec.parser_name, spec.parser_version) {
        return Err(BankingError::forbidden(format!(
            "unknown_parser:{}:{}",
            spec.parser_name, spec.parser_version
        )));
    }
    // Parser/source-kind agreement is declared, never inferred.
    let kind_ok = match spec.source_kind {
        ImportSourceKind::Csv => spec.parser_name == "csv",
        ImportSourceKind::Ofx | ImportSourceKind::Qfx => spec.parser_name == "ofx",
        ImportSourceKind::Mt940 => spec.parser_name == "mt940",
        ImportSourceKind::Camt053 => spec.parser_name == "camt053",
    };
    if !kind_ok {
        return Err(BankingError::forbidden("parser_kind_mismatch"));
    }
    // CSV requires the explicit mapping template — validate it up front.
    // Other parsers ignore mapping semantics but the payload still rides
    // the import record, so it stays bounded.
    if spec.parser_name == "csv" {
        super::mapping::parse(&spec.mapping)?;
    } else if spec.mapping.to_string().len() > MAX_MAPPING_BYTES {
        return Err(BankingError::forbidden("mapping.too_large"));
    }
    Ok(())
}

/// The resumable pipeline job, which parses and commits. Dedupe-keyed to the
/// import so a re-stage never spawns a twin.
async fn queue_job(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    import_id: Uuid,
) -> Result<(), BankingError> {
    jobs::queue::enqueue(
        tx,
        &inv.context.tenant_id(),
        &jobs::NewJob {
            handler: super::service::IMPORT_JOB_HANDLER.to_string(),
            handler_version: 1,
            dedupe_key: digest::import_job_dedupe(&import_id),
            input: json!({"import_id": import_id.to_string()}),
            entity_id: inv.envelope.entity_id,
            book_id: None,
            command_id: Some(inv.command_id),
            effect_id: None,
            due_at: None,
            max_attempts: 5,
            correlation_id: inv.envelope.correlation_id.clone(),
            causation_id: inv.envelope.causation_id.clone(),
        },
    )
    .await?;
    Ok(())
}

/// `banking.import.stage` — records the import (content + parser pin +
/// mapping + sha256), registers the evidence object (the file content
/// IS the provenance), and enqueues the resumable import job unless a
/// person is to check the lines first (`review`). The
/// `(entity, account, source_sha256)` UNIQUE makes re-staging the same
/// source an adopt — never a second import.
pub async fn stage(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    spec: &ImportStageSpec,
) -> Result<(BankImportRow, bool, Option<Uuid>), BankingError> {
    validate_stage(spec)?;
    let entity_id = inv.envelope.entity_id;
    let ctx = &inv.context;

    let account = accounts::get_for_update(tx, spec.bank_account_id)
        .await?
        .ok_or_else(|| BankingError::not_found("bank_account", spec.bank_account_id))?;
    if account.entity_id != entity_id {
        return Err(BankingError::not_found(
            "bank_account",
            spec.bank_account_id,
        ));
    }
    if account.status != "ACTIVE" {
        return Err(BankingError::forbidden("account_closed"));
    }

    let source_sha256 = digest::sha256_bytes_hex(&spec.content);
    let import_id = digest::import_id(&entity_id, &spec.bank_account_id, &source_sha256);

    // Claim first — the UNIQUE is the linearization point for
    // concurrent stages of the same source.
    let inserted = tx
        .query_one(rowutil::stmt(
            "INSERT INTO bank_imports \
             (import_id, entity_id, bank_account_id, source_kind, source_name, \
              source_sha256, content, content_bytes, parser_name, parser_version, \
              mapping, status, staged_command_id, staged_by_kind, staged_by_id) \
             VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5, $6, $7, $8::bigint, $9, $10, \
                     $11::jsonb, 'STAGED', $12::uuid, $13, $14::uuid) \
             ON CONFLICT (entity_id, bank_account_id, source_sha256) DO NOTHING \
             RETURNING import_id::text",
            vec![
                import_id.to_string().into(),
                entity_id.to_string().into(),
                spec.bank_account_id.to_string().into(),
                spec.source_kind.as_str().into(),
                spec.source_name.clone().into(),
                source_sha256.clone().into(),
                sea_orm::Value::Bytes(Some(Box::new(spec.content.clone()))),
                spec.content.len().to_string().into(),
                spec.parser_name.clone().into(),
                spec.parser_version.into(),
                spec.mapping.to_string().into(),
                inv.command_id.to_string().into(),
                ctx.principal().kind_str().into(),
                ctx.principal().id().to_string().into(),
            ],
        ))
        .await
        .map_err(BankingError::storage)?;

    let row = get_import_for_update(tx, import_id)
        .await?
        .ok_or_else(|| BankingError::dependency("import_claim_failed"))?;
    let deduplicated = inserted.is_none();
    if deduplicated {
        // The claim hit an earlier stage of the same source — the pinned
        // material must agree byte-for-byte or it's a conflict.
        if row.parser_name != spec.parser_name
            || row.parser_version != spec.parser_version
            || row.mapping != spec.mapping
            || row.source_kind != spec.source_kind.as_str()
        {
            return Err(BankingError::idempotency_conflict("bank_import", import_id));
        }
        // Staged before for a person to check, and now without: it goes in on
        // its own. An import that already has its job keeps that one.
        if !spec.review && row.status != "COMMITTED" {
            queue_job(tx, inv, import_id).await?;
        }
        let evidence_id = row.evidence_id;
        return Ok((row, true, evidence_id));
    }

    // Evidence: the file content is the import's provenance (P09) —
    // dedupe-on-content keeps a re-stage cheap.
    let evidence = objects::record(
        tx,
        ctx,
        &RecordDocumentInput {
            document_type: "BANK_STATEMENT".to_string(),
            origin_channel: OriginChannel::BatchImport,
            received_at: None,
            retention_class: RetentionClass::Accounting,
            book_id: None,
            source_media_object_id: None,
            source_bucket: "bank-imports".to_string(),
            source_object_key: import_id.to_string(),
            checksum_sha256: source_sha256.clone(),
            encryption_status: EncryptionStatus::Unknown,
            detail: json!({
                "source_kind": spec.source_kind.as_str(),
                "source_name": spec.source_name,
                "parser_name": spec.parser_name,
                "parser_version": spec.parser_version,
                "bank_account_id": spec.bank_account_id.to_string(),
            }),
            size_bytes: Some(spec.content.len() as i64),
            version_media_object_id: None,
        },
    )
    .await?;
    let evidence_id = evidence.object.evidence_id;
    tx.execute(rowutil::stmt(
        "UPDATE bank_imports SET evidence_id = $2::uuid, updated_at = NOW(), \
         row_version = row_version + 1 WHERE import_id = $1::uuid",
        vec![import_id.to_string().into(), evidence_id.to_string().into()],
    ))
    .await
    .map_err(BankingError::storage)?;

    if !spec.review {
        queue_job(tx, inv, import_id).await?;
    }

    let row = get_import(tx, import_id)
        .await?
        .ok_or_else(|| BankingError::dependency("import_inserted_vanished"))?;
    Ok((row, false, Some(evidence_id)))
}

/// `banking.import.parse` — normalize the pinned source into staged
/// rows. Every row claims `(import_id, row_index)` — re-parsing inserts
/// nothing twice. Malformed rows stage with their error + raw content;
/// unmapped fields + assumptions land on the import record. Raises nothing
/// for anyone: an import a person cancels must leave no reminder behind, so
/// the WorkItems come with the commit ([`source_workitems`]).
/// Writes no bank lines — commit is a separate command.
pub async fn parse(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    import_id: Uuid,
) -> Result<(BankImportRow, i64, i64), BankingError> {
    let import = get_import_for_update(tx, import_id)
        .await?
        .ok_or_else(|| BankingError::not_found("bank_import", import_id))?;
    if import.entity_id != inv.envelope.entity_id {
        return Err(BankingError::not_found("bank_import", import_id));
    }

    let content = import_content(tx, import_id).await?;
    // A few megabytes take a while to read: on a thread of its own, so that the
    // other requests this runtime serves go on.
    let (name, version) = (import.parser_name.clone(), import.parser_version);
    let mapping = import.mapping.clone();
    let report =
        tokio::task::spawn_blocking(move || parsers::parse(&name, version, &content, &mapping))
            .await
            .map_err(|_| BankingError::dependency("statement_reader_stopped"))??;

    let mut parsed = 0i64;
    let mut malformed = 0i64;
    for row in &report.rows {
        stage_row(tx, &import, row).await?;
        if row.parse_error.is_some() {
            malformed += 1;
        } else {
            parsed += 1;
        }
    }

    let stats = json!({
        "total_rows": report.rows.len() as i64,
        "parsed": parsed,
        "malformed": malformed,
    });
    // PARSED unless already further along (a re-parse after commit is a
    // dedupe no-op on the status surface).
    let next_status = if import.status == "COMMITTED" {
        "COMMITTED"
    } else {
        "PARSED"
    };
    tx.execute(rowutil::stmt(
        "UPDATE bank_imports SET \
           status = $2, stats = $3::jsonb, assumptions = $4::jsonb, \
           unmapped_fields = $5::jsonb, parsed_command_id = $6::uuid, \
           parsed_at = COALESCE(parsed_at, NOW()), updated_at = NOW(), \
           row_version = row_version + 1 \
         WHERE import_id = $1::uuid",
        vec![
            import_id.to_string().into(),
            next_status.into(),
            stats.to_string().into(),
            json!(report.assumptions).to_string().into(),
            json!(report.unmapped_fields).to_string().into(),
            inv.command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(BankingError::storage)?;

    let row = get_import(tx, import_id)
        .await?
        .ok_or_else(|| BankingError::dependency("import_updated_vanished"))?;
    Ok((row, parsed, malformed))
}

/// One staged row — claim `(import_id, row_index)`. Returns true when a
/// new row was written.
async fn stage_row(
    tx: &DatabaseTransaction,
    import: &BankImportRow,
    row: &ParsedRow,
) -> Result<bool, BankingError> {
    // A row the adapter calls clean must be complete — defensive.
    if row.parse_error.is_none()
        && (row.booking_date.is_none()
            || row.amount.is_none()
            || row.currency.is_none()
            || row.direction.is_none())
    {
        return Err(BankingError::dependency("parsed_row_incomplete"));
    }
    let fingerprint = match (
        row.booking_date.as_deref(),
        row.amount.as_deref(),
        row.currency.as_deref(),
        row.direction.as_deref(),
    ) {
        (Some(d), Some(a), Some(c), Some(dir)) => Some(digest::line_fingerprint(
            &import.entity_id,
            &import.bank_account_id,
            d,
            a,
            c,
            dir,
        )),
        _ => None,
    };
    let staged_row_id = digest::staged_row_id(&import.import_id, row.row_index);
    let key = digest::source_row_key(
        &import.entity_id,
        &import.bank_account_id,
        row.provider_ref.as_deref(),
        &import.source_sha256,
        row.row_index,
    );
    let status = if row.parse_error.is_some() {
        StagedRowStatus::Malformed
    } else {
        StagedRowStatus::Parsed
    };
    let raw = bounded_json(&row.raw);
    let res = tx
        .execute(rowutil::stmt(
            "INSERT INTO bank_import_rows \
             (staged_row_id, import_id, entity_id, bank_account_id, row_index, \
              source_row_key, provider_ref, line_fingerprint, booking_date, \
              value_date, amount, currency, direction, description, reference, \
              payee, raw, status, parse_error) \
             VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5, $6, $7, $8, \
                     $9::date, $10::date, $11::numeric, $12, $13, $14, $15, $16, \
                     $17::jsonb, $18, $19) \
             ON CONFLICT (import_id, row_index) DO NOTHING",
            vec![
                staged_row_id.to_string().into(),
                import.import_id.to_string().into(),
                import.entity_id.to_string().into(),
                import.bank_account_id.to_string().into(),
                row.row_index.into(),
                key.into(),
                row.provider_ref.clone().into(),
                fingerprint.into(),
                row.booking_date.clone().into(),
                row.value_date.clone().into(),
                row.amount.clone().into(),
                row.currency.clone().into(),
                row.direction.clone().into(),
                row.description
                    .as_ref()
                    .map(|s| truncate(s, MAX_TEXT_LEN))
                    .into(),
                row.reference
                    .as_ref()
                    .map(|s| truncate(s, MAX_KEY_LEN))
                    .into(),
                row.payee.as_ref().map(|s| truncate(s, MAX_KEY_LEN)).into(),
                raw.into(),
                status.as_str().into(),
                row.parse_error
                    .as_ref()
                    .map(|s| truncate(s, MAX_TEXT_LEN))
                    .into(),
            ],
        ))
        .await
        .map_err(BankingError::storage)?;
    Ok(res.rows_affected() > 0)
}

fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        s.to_string()
    } else {
        s.chars().take(max).collect()
    }
}

fn bounded_json(v: &serde_json::Value) -> String {
    let s = v.to_string();
    if s.len() <= MAX_ROW_JSON_BYTES {
        s
    } else {
        // Keep the row's identity + a bounded excerpt — never grow the
        // side-channel past the bound.
        json!({"truncated": true, "bytes": s.len(), "head": truncate(&s, 2048)}).to_string()
    }
}

/// What a committed import leaves for a person to look at: each row that could
/// not be read, and the source columns nothing was mapped to. Each is deduped,
/// so committing again raises nothing twice.
pub(super) async fn source_workitems(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    import: &BankImportRow,
    rows: &[StagedRow],
) -> Result<(), BankingError> {
    for row in rows.iter().filter(|r| r.status == "MALFORMED") {
        malformed_workitem(tx, inv, import, row).await?;
    }
    let fields: Vec<String> = import
        .unmapped_fields
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| f.as_str().map(str::to_string))
        .collect();
    if !fields.is_empty() {
        unmapped_workitem(tx, inv, import, &fields).await?;
    }
    Ok(())
}

/// One WorkItem per malformed row (deduped on `bank-malformed:{import}:
/// {row_index}`) — each carries the index, the parse error and a bounded
/// raw preview; review surfaces see exactly which rows need a human.
async fn malformed_workitem(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    import: &BankImportRow,
    row: &StagedRow,
) -> Result<(), BankingError> {
    let dedupe_key = format!("bank-malformed:{}:{}", import.import_id, row.row_index);
    workitem::create(
        tx,
        &inv.context,
        &NewWorkItem {
            item_type: "bank.import.row_malformed".to_string(),
            book_id: None,
            source_kind: Some("bank_import".to_string()),
            source_id: Some(import.import_id.to_string()),
            source_version: Some(1),
            title_key: "workitem.bank.import.row_malformed".to_string(),
            safe_parameters: json!({
                "import_id": import.import_id.to_string(),
                "row_index": row.row_index,
                "parse_error": row.parse_error.clone().unwrap_or_default(),
                "raw_preview": truncate(&row.raw.to_string(), 512),
            }),
            reason_code: Some("malformed_source_row".to_string()),
            priority: 0,
            due_at: None,
            queue: "banking".to_string(),
            available_actions: json!(["acknowledge", "resolve", "escalate"]),
            blocked_reasons: json!([]),
            evidence_refs: json!([]),
            required: false,
            dedupe_key,
        },
    )
    .await
    .map_err(BankingError::from)?;
    Ok(())
}

/// One WorkItem per import whose source carried fields the mapping never
/// bound — the list rides `safe_parameters` so review sees exactly what
/// the parser left uninterpreted.
async fn unmapped_workitem(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    import: &BankImportRow,
    fields: &[String],
) -> Result<(), BankingError> {
    let dedupe_key = format!("bank-unmapped:{}", import.import_id);
    // WorkItem JSON is bounded — show a capped excerpt of the field
    // names with the true total; the import record keeps the full list.
    let shown: Vec<String> = fields
        .iter()
        .take(WORKITEM_FIELD_CAP)
        .map(|f| truncate(f, MAX_FIELD_NAME_LEN))
        .collect();
    workitem::create(
        tx,
        &inv.context,
        &NewWorkItem {
            item_type: "bank.import.unmapped_fields".to_string(),
            book_id: None,
            source_kind: Some("bank_import".to_string()),
            source_id: Some(import.import_id.to_string()),
            source_version: Some(1),
            title_key: "workitem.bank.import.unmapped_fields".to_string(),
            safe_parameters: json!({
                "import_id": import.import_id.to_string(),
                "unmapped_fields": shown,
                "unmapped_field_count": fields.len() as i64,
            }),
            reason_code: Some("unmapped_source_fields".to_string()),
            priority: 0,
            due_at: None,
            queue: "banking".to_string(),
            available_actions: json!(["acknowledge", "resolve", "escalate"]),
            blocked_reasons: json!([]),
            evidence_refs: json!([]),
            required: false,
            dedupe_key,
        },
    )
    .await
    .map_err(BankingError::from)?;
    Ok(())
}
