//! The worker's side: read a file, post an approved import, undo a posted one.
//! One thing a [`step`], each under a lease in its own row, so a worker that
//! stops leaves something another can pick up.

use std::path::Path;
use std::sync::Arc;

use sea_orm::ConnectionTrait;
use serde_json::json;
use uuid::Uuid;

use super::store::Import;
use super::table::{self, Layout, Settings};
use super::{post, tally, Read, Role};
use crate::db::DbRegistry;
use crate::document_process;
use crate::enterprise::in_workspace;
use crate::finance::authorization::{
    resolve_context, Principal, RequestChannel, ResolvedExecutionContext, Selection,
};
use crate::finance::commands::error::CommandError;
use crate::finance::setup::opening;
use crate::media::{MediaBackend, MediaBackendError};
use crate::ocr::OcrError;
use crate::workspaces::{sql, WorkspaceError};

const READ_MINUTES: i64 = 10;
/// How often a file is tried whose reading stops half way, taking its process or
/// the whole worker with it, before it is given up.
const MAX_ATTEMPTS: i32 = 3;
/// Posting thousands of documents is one transaction.
const POST_MINUTES: i64 = 60;
/// Rows written by one statement.
const CHUNK: usize = 1_000;

const FREE: &str = "(lease_until IS NULL OR lease_until < now())";

/// Whether [`step`] has anything to do.
pub async fn has_work(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
) -> Result<bool, WorkspaceError> {
    in_workspace(registry, ctx, |tx| {
        Box::pin(async move {
            // Partly migrated workspaces are served too.
            if !crate::finance::documents_out::table_exists(tx, "client_imports").await? {
                return Ok(false);
            }
            let row = tx
                .query_one(sql(
                    &format!(
                        "SELECT EXISTS (SELECT 1 FROM client_import_files \
                                         WHERE state = 'WAITING' AND {FREE}) \
                             OR EXISTS (SELECT 1 FROM client_imports \
                                         WHERE state IN ('POSTING', 'REVERSING') AND {FREE}) \
                             AS work"
                    ),
                    vec![],
                ))
                .await?
                .ok_or(WorkspaceError::Storage)?;
            Ok(row.try_get("", "work")?)
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

struct Waiting {
    file_id: Uuid,
    role: Role,
    key: String,
    /// As stored: a file whose settings changed meanwhile is read again.
    settings: String,
}

async fn claim_file(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
) -> Result<Option<Waiting>, WorkspaceError> {
    in_workspace(registry, ctx, |tx| {
        Box::pin(async move {
            tx.execute(sql(
                &format!(
                    "WITH given_up AS ( \
                       UPDATE client_import_files \
                          SET state = 'FAILED', layout = '{{}}'::jsonb, skipped = '[]'::jsonb, \
                              row_count = 0, lease_until = NULL, problems = $2::jsonb \
                        WHERE state = 'WAITING' AND {FREE} AND attempts >= $1 \
                        RETURNING file_id) \
                     DELETE FROM client_import_rows r USING given_up g \
                      WHERE r.file_id = g.file_id"
                ),
                vec![
                    MAX_ATTEMPTS.into(),
                    json!([format!(
                        "This file could not be read in {MAX_ATTEMPTS} tries. \
                         Export it again, or in parts."
                    )])
                    .to_string()
                    .into(),
                ],
            ))
            .await?;
            let Some(row) = tx
                .query_one(sql(
                    &format!(
                        "UPDATE client_import_files f \
                            SET lease_until = now() + interval '{READ_MINUTES} minutes', \
                                attempts = attempts + 1 \
                           FROM media_objects m \
                          WHERE m.id = f.media_object_id AND f.file_id = ( \
                                SELECT file_id FROM client_import_files \
                                 WHERE state = 'WAITING' AND {FREE} \
                                 ORDER BY created_at, file_id LIMIT 1 FOR UPDATE SKIP LOCKED) \
                          RETURNING f.file_id, f.role, m.object_key, f.settings::text AS settings"
                    ),
                    vec![],
                ))
                .await?
            else {
                return Ok(None);
            };
            Ok(Some(Waiting {
                file_id: row.try_get("", "file_id")?,
                role: Role::parse(&row.try_get::<String>("", "role")?)
                    .ok_or(WorkspaceError::Storage)?,
                key: row.try_get("", "object_key")?,
                settings: row.try_get("", "settings")?,
            }))
        })
    })
    .await
}

/// Leave a claimed file for another try: at once when its reading stopped, in a
/// minute when nothing could read it now, which is no try at all.
async fn let_go(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    file_id: Uuid,
    busy: bool,
) -> Result<(), WorkspaceError> {
    in_workspace(registry, ctx, move |tx| {
        Box::pin(async move {
            tx.execute(sql(
                "UPDATE client_import_files \
                    SET lease_until = CASE WHEN $2 THEN now() + interval '1 minute' END, \
                        attempts = CASE WHEN $2 THEN GREATEST(attempts - 1, 0) ELSE attempts END \
                  WHERE file_id = $1 AND state = 'WAITING'",
                vec![file_id.into(), busy.into()],
            ))
            .await?;
            Ok(())
        })
    })
    .await
}

/// Read a file's bytes. Pure, and called only in the isolated document process.
/// `Err`: the file as a whole, in words.
pub fn understand(bytes: &[u8], role: Role, settings: &Settings) -> Result<(Layout, Read), String> {
    if role == Role::Masters {
        return Ok((Layout::default(), tally::read(bytes, settings)?));
    }
    let grid = table::grid(bytes)?;
    let layout = table::look(&grid, role);
    // Before a person has said, the suggestion shows what it would give.
    let used = if settings.columns.is_empty() {
        Settings {
            columns: layout.suggested.clone(),
            date_order: settings.date_order.or(layout.date_order),
            negative_is_debit: settings.negative_is_debit,
        }
    } else {
        Settings {
            date_order: settings.date_order.or(layout.date_order),
            ..settings.clone()
        }
    };
    let read = table::read(&grid, role, layout.heading_row, &used);
    Ok((layout, read))
}

async fn read_file(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    media: &MediaBackend,
    host: Option<&Path>,
    file: Waiting,
) -> Result<(), WorkspaceError> {
    let cap = crate::media::max_bytes().unwrap_or(u64::MAX);
    let understood = match media.get(&file.key, cap).await {
        Ok(Some(bytes)) => {
            let settings: Settings = serde_json::from_str(&file.settings).unwrap_or_default();
            let host = host.map(Path::to_path_buf);
            match document_process::read_import(file.role, settings, bytes, host).await {
                Ok(understood) => understood,
                Err(OcrError::Limit(_)) => {
                    Err("This file is too large. Export it in parts.".to_string())
                }
                Err(OcrError::Timeout(_)) => {
                    Err("Reading this file took too long. Export it in parts.".to_string())
                }
                Err(error) => {
                    tracing::warn!(%error, file = %file.file_id, "an import file was not read");
                    let busy = matches!(error, OcrError::Busy(_));
                    return let_go(registry, ctx, file.file_id, busy).await;
                }
            }
        }
        Ok(None) => Err("The uploaded file is no longer there. Upload it again.".to_string()),
        Err(MediaBackendError::TooLarge { .. }) => {
            Err("This file is too large. Export it in parts.".to_string())
        }
        // The store did not answer: the lease ends and it is tried again.
        Err(error) => {
            tracing::warn!(%error, "an import file could not be fetched");
            return Ok(());
        }
    };
    let (state, layout, read) = match understood {
        Ok((layout, read)) => ("READ", layout, read),
        Err(why) => (
            "FAILED",
            Layout::default(),
            Read {
                problems: vec![why],
                ..Read::default()
            },
        ),
    };
    let encode = |value: Result<serde_json::Value, serde_json::Error>| {
        value
            .map(|v| v.to_string())
            .map_err(|_| WorkspaceError::Storage)
    };
    let layout = encode(serde_json::to_value(&layout))?;
    let count = i32::try_from(read.rows.len()).unwrap_or(i32::MAX);
    let mut chunks = Vec::new();
    for (index, chunk) in read.rows.chunks(CHUNK).enumerate() {
        let rows: Vec<serde_json::Value> = chunk
            .iter()
            .enumerate()
            .map(|(n, row)| json!({ "o": index * CHUNK + n, "k": row.kind(), "d": row }))
            .collect();
        chunks.push(serde_json::Value::Array(rows).to_string());
    }
    let (problems, skipped) = (json!(read.problems), json!(read.skipped));
    in_workspace(registry, ctx, move |tx| {
        Box::pin(async move {
            let done = tx
                .execute(sql(
                    "UPDATE client_import_files \
                        SET state = $2, layout = $3::jsonb, problems = $4::jsonb, \
                            skipped = $5::jsonb, row_count = $6, lease_until = NULL \
                      WHERE file_id = $1 AND state = 'WAITING' AND settings = $7::jsonb",
                    vec![
                        file.file_id.into(),
                        state.into(),
                        layout.into(),
                        problems.to_string().into(),
                        skipped.to_string().into(),
                        count.into(),
                        file.settings.into(),
                    ],
                ))
                .await?;
            if done.rows_affected() == 0 {
                return Ok(());
            }
            tx.execute(sql(
                "DELETE FROM client_import_rows WHERE file_id = $1",
                vec![file.file_id.into()],
            ))
            .await?;
            for chunk in chunks {
                tx.execute(sql(
                    "INSERT INTO client_import_rows (file_id, ordinal, kind, data) \
                     SELECT $1, x.o, x.k, x.d \
                     FROM jsonb_to_recordset($2::jsonb) AS x(o integer, k text, d jsonb)",
                    vec![file.file_id.into(), chunk.into()],
                ))
                .await?;
            }
            Ok(())
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// Posting and undoing
// ---------------------------------------------------------------------------

struct Asked {
    import: Import,
    entity_id: Uuid,
    by: Uuid,
    digest: Option<String>,
    reason: Option<String>,
}

async fn claim_import(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
) -> Result<Option<Asked>, WorkspaceError> {
    in_workspace(registry, ctx, |tx| {
        Box::pin(async move {
            let Some(row) = tx
                .query_one(sql(
                    &format!(
                        "UPDATE client_imports \
                            SET lease_until = now() + interval '{POST_MINUTES} minutes' \
                          WHERE import_id = (SELECT import_id FROM client_imports \
                                 WHERE state IN ('POSTING', 'REVERSING') AND {FREE} \
                                 ORDER BY updated_at LIMIT 1 FOR UPDATE SKIP LOCKED) \
                          RETURNING import_id, entity_id, book_id, as_of_date, state, version, \
                                    batch_id, asked_by, plan_digest::text AS plan_digest, \
                                    asked_reason"
                    ),
                    vec![],
                ))
                .await?
            else {
                return Ok(None);
            };
            Ok(Some(Asked {
                import: Import {
                    id: row.try_get("", "import_id")?,
                    book_id: row.try_get("", "book_id")?,
                    as_of: row.try_get("", "as_of_date")?,
                    state: row.try_get("", "state")?,
                    version: row.try_get("", "version")?,
                    batch_id: row.try_get("", "batch_id")?,
                },
                entity_id: row.try_get("", "entity_id")?,
                by: row
                    .try_get::<Option<Uuid>>("", "asked_by")?
                    .ok_or(WorkspaceError::Storage)?,
                digest: row.try_get("", "plan_digest")?,
                reason: row.try_get("", "asked_reason")?,
            }))
        })
    })
    .await
}

/// Why a posting or reversal did not happen, for the person who asked.
pub fn in_words(error: &CommandError) -> String {
    let reason = error.reason();
    let after = |prefix: &str| reason.strip_prefix(prefix).map(str::to_string);
    if let Some(problem) = after("import_problem:") {
        return problem;
    }
    if let Some(items) = after("opening_items_in_use:") {
        return format!(
            "These have been paid or allocated since: {}. Undo that first.",
            items.replace(',', ", ")
        );
    }
    if let Some(capability) = after("capability:") {
        return format!("You no longer have the access this needs ({capability}).");
    }
    if let Some(row) = after("import_row:") {
        return format!("A contact could not be created: {row}.");
    }
    if let Some(problem) = after("opening_has_problems:") {
        return problem
            .split_once(':')
            .map_or(problem.clone(), |(_, words)| words.to_string());
    }
    match reason {
        "import_plan_changed" => {
            "The files, the choices or the books changed since the review. Review it again."
                .to_string()
        }
        r if r.starts_with("opening_already_posted") => {
            "Opening balances were posted meanwhile. Reverse them first.".to_string()
        }
        r if error.code() == "PERIOD_CLOSED" || r.contains("period") => {
            "The period of the opening date is closed.".to_string()
        }
        _ => format!("Nothing was posted ({reason})."),
    }
}

async fn finish(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    asked: &Asked,
    state: &'static str,
    problem: Option<String>,
) -> Result<(), WorkspaceError> {
    let (id, version, was) = (
        asked.import.id,
        asked.import.version,
        asked.import.state.clone(),
    );
    in_workspace(registry, ctx, move |tx| {
        Box::pin(async move {
            tx.execute(sql(
                "UPDATE client_imports SET state = $4, problem = $5, lease_until = NULL, \
                        updated_at = NOW() \
                 WHERE import_id = $1 AND version = $2 AND state = $3",
                vec![
                    id.into(),
                    version.into(),
                    was.into(),
                    state.into(),
                    problem
                        .map(|p| p.chars().take(1_000).collect::<String>())
                        .into(),
                ],
            ))
            .await?;
            Ok(())
        })
    })
    .await
}

async fn carry_out(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    asked: Asked,
) -> Result<(), WorkspaceError> {
    // The person's own access, as it is now.
    let person = resolve_context(
        registry,
        RequestChannel::Worker,
        Principal::User(asked.by),
        ctx.tenant_id(),
        &Selection {
            entity_id: Some(asked.entity_id),
            book_id: Some(asked.import.book_id),
            correlation_id: Some(format!("client-import:{}", asked.import.id)),
            causation_id: None,
        },
    )
    .await;
    let posting = asked.import.state == "POSTING";
    let back = if posting { "OPEN" } else { "POSTED" };
    let done = match person {
        Err(_) => Err("You no longer have access to this workspace.".to_string()),
        Ok(person) if posting => {
            let digest = asked.digest.clone().unwrap_or_default();
            // Its state is moved by the command itself.
            match post::post(registry, &person, &asked.import, digest).await {
                Ok(_) => return Ok(()),
                Err(error) => Err(in_words(&error)),
            }
        }
        Ok(person) => match asked.import.batch_id {
            None => Err("There is nothing to undo.".to_string()),
            Some(batch_id) => opening::reverse(
                registry,
                &person,
                &format!(
                    "client-import-undo:{}:{}",
                    asked.import.id, asked.import.version
                ),
                opening::ReverseSpec {
                    batch_id,
                    reason: asked.reason.clone().unwrap_or_default(),
                    accounting_date: None,
                },
            )
            .await
            .map(|_| ())
            .map_err(|error| in_words(&error)),
        },
    };
    match done {
        Ok(()) => finish(registry, ctx, &asked, "REVERSED", None).await,
        Err(why) => finish(registry, ctx, &asked, back, Some(why)).await,
    }
}

/// Read one file, or post or undo one import. `false`: nothing is waiting.
/// `host` is the program whose isolated mode reads files; `None` is this one.
pub async fn step(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    media: &Arc<MediaBackend>,
    host: Option<&Path>,
) -> Result<bool, WorkspaceError> {
    if let Some(file) = claim_file(registry, ctx).await? {
        read_file(registry, ctx, media, host, file).await?;
        return Ok(true);
    }
    if let Some(asked) = claim_import(registry, ctx).await? {
        carry_out(registry, ctx, asked).await?;
        return Ok(true);
    }
    Ok(false)
}
