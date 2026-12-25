//! `tax.gst.gstr2b.import` (`india-gst-returns` requirement 3.1): keep a
//! GSTR-2B file a person downloaded, as an evidence object, with what was read
//! from it. The bytes are fetched and parsed before the command opens its
//! transaction, and the command itself carries only the file's digest.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use super::gstr2b::{parse, Statement, FILE_KEY, MAX_BYTES, SCHEMA_VERSION};
use super::review::digest_of;
use super::{
    col, filing, lock_entity, month_text, parse_month, registration, require_person, stmt,
    Registration,
};
use crate::db::{routing, DbRegistry};
use crate::finance::authorization::{open_routing_target, ResolvedExecutionContext};
use crate::finance::commands::uow::{self, Invocation};
use crate::finance::commands::{CommandError, Execution};
use crate::finance::evidence::objects;
use crate::media::backend::sha256_hex;
use crate::media::{MediaBackend, MediaBackendError};
use crate::tax::commands::{envelope, prepare, recorded, require_configure};
use crate::tax::store;

pub const IMPORT_OPERATION: &str = "tax.gst.gstr2b.import";
/// What the evidence object of a GSTR-2B file must be registered as.
pub const DOCUMENT_TYPE: &str = "GSTR2B_STATEMENT";

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Import {
    pub registration_id: Uuid,
    /// `YYYY-MM`.
    pub period: String,
    /// The uploaded file, registered with `evidence.register` as
    /// [`DOCUMENT_TYPE`].
    pub evidence_id: Uuid,
    /// The version the person was looking at; 0 when none was imported.
    pub expected_version: i32,
}

/// The file's place in the vault, once it is proven to be this entity's.
struct Source {
    own: Registration,
    object_key: String,
    checksum: String,
}

async fn locate(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    input: &Import,
) -> Result<Source, CommandError> {
    let own = registration(tx, &input.registration_id).await?;
    let evidence = objects::fetch_in_scope(tx, ctx, input.evidence_id).await?;
    if evidence.document_type != DOCUMENT_TYPE {
        return Err(CommandError::forbidden("gstr2b_evidence_kind"));
    }
    if evidence.redacted_at.is_some() {
        return Err(CommandError::forbidden("gstr2b_evidence_redacted"));
    }
    let media_id = evidence
        .source_media_object_id
        .ok_or_else(|| CommandError::forbidden("gstr2b_evidence_unanchored"))?;
    let row = tx
        .query_one(stmt(
            "SELECT checksum_sha256, object_key FROM media_objects WHERE id = $1::uuid",
            vec![media_id.to_string().into()],
        ))
        .await
        .map_err(CommandError::storage)?
        .ok_or_else(|| CommandError::not_found("media_object", media_id))?;
    let checksum: String = col(&row, "checksum_sha256")?;
    if checksum != evidence.checksum_sha256 {
        return Err(CommandError::forbidden("gstr2b_evidence_drift"));
    }
    // The pack names the format; a pack pinned to another one is not read with
    // the wrong field names.
    let catalog = store::load_catalog_tx(tx, Some(ctx.entity_id())).await?;
    let pinned = catalog
        .descriptor("in-gst", "IN")
        .and_then(|d| d.return_file(FILE_KEY))
        .map(|f| f.schema_version.clone());
    if pinned.as_deref() != Some(SCHEMA_VERSION) {
        return Err(CommandError::forbidden("gstr2b_format_not_supported"));
    }
    Ok(Source {
        own,
        object_key: col(&row, "object_key")?,
        checksum,
    })
}

async fn read_file(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    input: &Import,
    media: Option<&MediaBackend>,
) -> Result<(Statement, String), CommandError> {
    let backend = media.ok_or_else(|| CommandError::dependency("media_backend_unconfigured"))?;
    let target = open_routing_target(registry, ctx.route())
        .await
        .map_err(CommandError::from)?;
    let (owned, wanted) = (ctx.clone(), input.clone());
    let source =
        routing::with_tenant_connection::<Source, CommandError, _>(registry, target, move |tx| {
            Box::pin(async move { locate(tx, &owned, &wanted).await })
        })
        .await?;
    let bytes = match backend.get(&source.object_key, MAX_BYTES as u64).await {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Err(CommandError::forbidden("gstr2b_file_missing")),
        Err(MediaBackendError::TooLarge { .. }) => {
            return Err(CommandError::forbidden("gstr2b_file_too_large"))
        }
        Err(e) => return Err(CommandError::dependency(format!("media:{e}"))),
    };
    if sha256_hex(&bytes) != source.checksum {
        return Err(CommandError::forbidden("gstr2b_file_checksum"));
    }
    let statement = parse(&bytes, &source.own.gstin, &input.period)
        .map_err(|e| CommandError::forbidden(e.0))?;
    Ok((statement, source.checksum))
}

async fn record(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    input: &Import,
    statement: &Statement,
    checksum: &str,
) -> Result<Value, CommandError> {
    let entity_id = inv.context.entity_id();
    lock_entity(tx, &entity_id).await?;
    let own = registration(tx, &input.registration_id).await?;
    // The GSTIN was compared before the transaction opened.
    if own.gstin != statement.gstin {
        return Err(CommandError::forbidden("gstr2b_other_gstin"));
    }
    let latest = tx
        .query_one(stmt(
            "SELECT version, raw_sha256 FROM gstr2b_statements \
             WHERE entity_id = $1::uuid AND registration_id = $2::uuid AND period = $3 \
             ORDER BY version DESC LIMIT 1",
            vec![
                entity_id.to_string().into(),
                own.id.to_string().into(),
                input.period.clone().into(),
            ],
        ))
        .await
        .map_err(CommandError::storage)?;
    let (current, same) = match &latest {
        Some(row) => (
            col::<i32>(row, "version")?,
            col::<String>(row, "raw_sha256")? == checksum,
        ),
        None => (0, false),
    };
    let outcome = |version: i32, unchanged: bool| {
        json!({
            "registration_id": own.id.to_string(),
            "period": input.period,
            "version": version,
            "rows": statement.rows.len(),
            "complete": statement.complete(),
            "unsupported_tables": statement.unsupported_tables,
            "raw_sha256": checksum,
            "unchanged": unchanged,
        })
    };
    if same {
        return Ok(outcome(current, true));
    }
    let month = parse_month("period", &input.period)?;
    filing::refuse_if_filed(tx, &entity_id, &own.id, month).await?;
    if current != input.expected_version {
        return Err(CommandError::version_conflict("gstr2b_statement", own.id));
    }
    let parsed =
        serde_json::to_value(statement).map_err(|_| CommandError::dependency("gstr2b_encode"))?;
    tx.execute(stmt(
        "INSERT INTO gstr2b_statements \
         (entity_id, registration_id, period, version, evidence_id, raw_sha256, schema_version, \
          parsed, parsed_digest, complete, unsupported_tables, row_count, created_by, command_id) \
         VALUES ($1::uuid, $2::uuid, $3, $4, $5::uuid, $6, $7, $8::jsonb, $9, $10, $11::jsonb, \
                 $12, $13::uuid, $14::uuid)",
        vec![
            entity_id.to_string().into(),
            own.id.to_string().into(),
            input.period.clone().into(),
            (current + 1).into(),
            input.evidence_id.to_string().into(),
            checksum.to_string().into(),
            SCHEMA_VERSION.into(),
            parsed.to_string().into(),
            digest_of(&parsed).into(),
            statement.complete().into(),
            json!(statement.unsupported_tables).to_string().into(),
            i32::try_from(statement.rows.len())
                .unwrap_or(i32::MAX)
                .into(),
            inv.context.principal().id().to_string().into(),
            inv.command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(CommandError::storage)?;
    Ok(outcome(current + 1, false))
}

/// `tax.gst.gstr2b.import`: a person's direct call only.
pub async fn import(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    key: &str,
    input: Import,
    media: Option<&MediaBackend>,
) -> Result<Execution, CommandError> {
    require_person(ctx)?;
    require_configure(ctx)?;
    if !ctx.has_scope("media:read") {
        return Err(CommandError::forbidden("scope:media:read"));
    }
    parse_month("period", &input.period)?;
    prepare(registry, ctx).await?;
    let (statement, checksum) = read_file(registry, ctx, &input, media).await?;
    let mut payload =
        serde_json::to_value(&input).map_err(|_| CommandError::dependency("gstr2b_encode"))?;
    payload["raw_sha256"] = json!(checksum);
    let id = format!("{}:{}", input.registration_id, input.period);
    let env = envelope(ctx, IMPORT_OPERATION, key, id.clone(), payload);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let result = record(tx, &inv, &input, &statement, &checksum).await?;
            let id = format!("{id}:{}", result["version"]);
            Ok(recorded(
                "GSTR2B_STATEMENT",
                "gstr2b-statement",
                &id,
                result,
            ))
        })
    })
    .await
}

/// A stored statement.
#[derive(Debug, Clone, PartialEq)]
pub struct Stored {
    pub version: i32,
    pub evidence_id: String,
    pub raw_sha256: String,
    pub imported_at: String,
    pub digest: String,
    pub statement: Statement,
}

/// A month's statement, the latest when no version is named.
pub async fn stored(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    registration_id: &Uuid,
    month: chrono::NaiveDate,
    version: Option<i32>,
) -> Result<Option<Stored>, CommandError> {
    let row = tx
        .query_one(stmt(
            "SELECT version, evidence_id::text AS evidence_id, raw_sha256, created_at, \
                    parsed::text AS parsed, parsed_digest \
             FROM gstr2b_statements \
             WHERE entity_id = $1::uuid AND registration_id = $2::uuid AND period = $3 \
               AND ($4::int IS NULL OR version = $4::int) \
             ORDER BY version DESC LIMIT 1",
            vec![
                entity_id.to_string().into(),
                registration_id.to_string().into(),
                month_text(month).into(),
                version.into(),
            ],
        ))
        .await
        .map_err(CommandError::storage)?;
    let Some(row) = row else { return Ok(None) };
    let parsed: Value = serde_json::from_str(&col::<String>(&row, "parsed")?)
        .map_err(|_| CommandError::dependency("gstr2b_decode"))?;
    let digest: String = col(&row, "parsed_digest")?;
    if digest_of(&parsed) != digest {
        return Err(CommandError::dependency("gstr2b_digest_mismatch"));
    }
    Ok(Some(Stored {
        version: col(&row, "version")?,
        evidence_id: col(&row, "evidence_id")?,
        raw_sha256: col(&row, "raw_sha256")?,
        imported_at: crate::render::format_utc_isoformat(col(&row, "created_at")?),
        digest,
        statement: serde_json::from_value(parsed)
            .map_err(|_| CommandError::dependency("gstr2b_decode"))?,
    }))
}
