//! Files an owner asks for: the audit log of a period, or the whole workspace.
//!
//! The worker lane [`step`] prepares one export at a time, one step a pass: every
//! table in one read-only snapshot, then the documents a part at a time, then a
//! manifest that says what is inside and what was left out. A step holds a lease;
//! file names are fixed, so a step that runs again writes the same files.

use std::sync::Arc;

use chrono::{DateTime, NaiveDate, Utc};
use sea_orm::{ConnectionTrait, DatabaseTransaction, QueryResult, TransactionTrait};
use serde_json::{json, Value};
use uuid::Uuid;

use super::zip::{csv_line, Zip};
use super::{in_workspace, log};
use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::media::backend::{sanitize_filename, sha256_hex};
use crate::media::MediaBackend;
use crate::render::format_utc_isoformat;
use crate::workspaces::{sql, WorkspaceError};

pub const OP_REQUEST: &str = "workspace.export.request";
pub const OP_DOWNLOAD: &str = "workspace.export.download";

/// How long prepared files are kept.
pub const KEEP_DAYS: i64 = 7;
/// Failures in a row that end an export.
pub const MAX_FAILURES: i32 = 5;
/// About how much one archive holds before the next is started.
const PART_BYTES: usize = 48 * 1024 * 1024;
/// The largest file inside an archive for a table; a longer table goes on in
/// another file.
const TABLE_BYTES: usize = 24 * 1024 * 1024;
const FETCH_ROWS: usize = 500;
const LEASE_MINUTES: i64 = 30;

/// Tables that are never exported, with the reason the manifest gives.
pub const SECRET_TABLES: &[(&str, &str)] = &[
    ("bank_detail_secrets", "sealed bank account numbers"),
    (
        "ai_call_records",
        "sealed AI records; export them from the AI activity log",
    ),
    ("webhook_endpoints", "holds signing secrets"),
    ("workspace_exports", "this list of exports"),
    ("worker_heartbeats", "the service's own bookkeeping"),
    ("seaql_migrations", "the service's own bookkeeping"),
];

/// Columns that are never exported, in any table. Binary columns are left out
/// as well.
pub const SECRET_COLUMNS: &[&str] = &[
    "webhook_secret",
    "secret_ref",
    "payee_secret_ref",
    "credential_ref",
    "token",
    "token_hash",
];

fn hidden_table(name: &str) -> bool {
    SECRET_TABLES.iter().any(|(table, _)| *table == name)
}

/// Whether a column is left out, by name and type.
pub fn hidden_column(name: &str, data_type: &str) -> bool {
    data_type == "bytea" || SECRET_COLUMNS.contains(&name)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Audit,
    Workspace,
}

impl Kind {
    pub fn parse(raw: &str) -> Option<Kind> {
        match raw {
            "audit" => Some(Kind::Audit),
            "workspace" => Some(Kind::Workspace),
            _ => None,
        }
    }
    fn stored(self) -> &'static str {
        match self {
            Kind::Audit => "AUDIT",
            Kind::Workspace => "WORKSPACE",
        }
    }
}

const COLUMNS: &str = "id::text AS id, kind, from_date::text AS from_date, \
     to_date::text AS to_date, status, files::text AS files, failure, \
     requested_by::text AS requested_by, requested_at, ready_at, expires_at";

fn view(row: &QueryResult) -> Result<Value, sea_orm::DbErr> {
    let time = |column: &str| -> Result<Option<String>, sea_orm::DbErr> {
        Ok(row
            .try_get::<Option<DateTime<Utc>>>("", column)?
            .map(format_utc_isoformat))
    };
    let status: String = row.try_get("", "status")?;
    let files: Vec<Value> =
        serde_json::from_str(&row.try_get::<String>("", "files")?).unwrap_or_default();
    // Where the files are kept is ours to know.
    let files: Vec<Value> = files
        .iter()
        .filter(|_| status == "READY")
        .map(|f| json!({ "name": f["name"], "bytes": f["bytes"], "sha256": f["sha256"] }))
        .collect();
    Ok(json!({
        "id": row.try_get::<String>("", "id")?,
        "kind": row.try_get::<String>("", "kind")?.to_ascii_lowercase(),
        "from": row.try_get::<Option<String>>("", "from_date")?,
        "to": row.try_get::<Option<String>>("", "to_date")?,
        "status": status.to_ascii_lowercase(),
        "files": files,
        "failure": row.try_get::<Option<String>>("", "failure")?,
        "requested_by": row.try_get::<String>("", "requested_by")?,
        "requested_at": time("requested_at")?,
        "ready_at": time("ready_at")?,
        "expires_at": time("expires_at")?,
    }))
}

/// The workspace's exports, newest first.
pub async fn list(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
) -> Result<Vec<Value>, WorkspaceError> {
    in_workspace(registry, ctx, |tx| {
        Box::pin(async move {
            let rows = tx
                .query_all(sql(
                    &format!(
                        "SELECT {COLUMNS} FROM workspace_exports \
                         ORDER BY requested_at DESC, id DESC LIMIT 50"
                    ),
                    vec![],
                ))
                .await?;
            Ok(rows.iter().map(view).collect::<Result<_, _>>()?)
        })
    })
    .await
}

/// Ask for an export. One at a time: asking again while one is being prepared
/// is refused.
pub async fn request(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    owner: Uuid,
    kind: Kind,
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
) -> Result<Value, WorkspaceError> {
    if kind == Kind::Workspace && (from.is_some() || to.is_some()) {
        return Err(WorkspaceError::Invalid(
            "a whole workspace is exported as it is now; leave the dates out",
        ));
    }
    if from.zip(to).is_some_and(|(from, to)| from > to) {
        return Err(WorkspaceError::Invalid("from must not be after to"));
    }
    let id = Uuid::new_v4();
    let who = ctx.clone();
    in_workspace(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = tx
                .query_one(sql(
                    &format!(
                        "INSERT INTO workspace_exports (id, kind, from_date, to_date, requested_by) \
                         VALUES ($1::uuid, $2, $3::date, $4::date, $5::uuid) \
                         ON CONFLICT DO NOTHING RETURNING {COLUMNS}"
                    ),
                    vec![
                        id.to_string().into(),
                        kind.stored().into(),
                        from.map(|d| d.to_string()).into(),
                        to.map(|d| d.to_string()).into(),
                        owner.to_string().into(),
                    ],
                ))
                .await?
                .ok_or(WorkspaceError::Conflict(
                    "an export is already being prepared",
                ))?;
            let made = view(&row)?;
            log(tx, &who, OP_REQUEST, made.clone()).await?;
            Ok(made)
        })
    })
    .await
}

/// One prepared file's bytes. The download is in the audit log before the bytes
/// are read.
pub async fn download(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    media: &MediaBackend,
    id: Uuid,
    name: String,
) -> Result<Vec<u8>, WorkspaceError> {
    let who = ctx.clone();
    let key = in_workspace(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = tx
                .query_one(sql(
                    "SELECT f->>'key' AS key FROM workspace_exports e, \
                            jsonb_array_elements(e.files) f \
                     WHERE e.id = $1::uuid AND e.status = 'READY' AND e.expires_at > now() \
                       AND f->>'name' = $2",
                    vec![id.to_string().into(), name.clone().into()],
                ))
                .await?
                .ok_or(WorkspaceError::NotFound)?;
            log(
                tx,
                &who,
                OP_DOWNLOAD,
                json!({ "export_id": id.to_string(), "file": name }),
            )
            .await?;
            Ok(row.try_get::<String>("", "key")?)
        })
    })
    .await?;
    media
        .get(&key, u64::MAX)
        .await
        .map_err(|_| WorkspaceError::Storage)?
        .ok_or(WorkspaceError::NotFound)
}

// ---------------------------------------------------------------------------
// the worker's side
// ---------------------------------------------------------------------------

/// Archives being filled; a full one is stored and the next is started.
struct Parts<'a> {
    media: &'a MediaBackend,
    folder: &'a str,
    stem: &'static str,
    next: i32,
    zip: Zip,
    files: Vec<Value>,
}

async fn keep(
    media: &MediaBackend,
    folder: &str,
    name: String,
    content_type: &str,
    bytes: &[u8],
) -> Result<Value, WorkspaceError> {
    let key = format!("{folder}/{name}");
    media
        .put(&key, content_type, bytes)
        .await
        .map_err(|error| {
            tracing::error!(%error, "an export file could not be stored");
            WorkspaceError::Storage
        })?;
    Ok(json!({ "name": name, "key": key, "bytes": bytes.len(), "sha256": sha256_hex(bytes) }))
}

impl<'a> Parts<'a> {
    fn new(media: &'a MediaBackend, folder: &'a str, stem: &'static str, next: i32) -> Self {
        Parts {
            media,
            folder,
            stem,
            next,
            zip: Zip::default(),
            files: Vec::new(),
        }
    }

    async fn add(&mut self, name: &str, bytes: &[u8]) -> Result<(), WorkspaceError> {
        if !self.zip.is_empty() && self.zip.len() + bytes.len() > PART_BYTES {
            self.flush().await?;
        }
        self.zip
            .add(name, bytes)
            .map_err(|_| WorkspaceError::Storage)
    }

    async fn flush(&mut self) -> Result<(), WorkspaceError> {
        if self.zip.is_empty() {
            return Ok(());
        }
        let bytes = std::mem::take(&mut self.zip)
            .finish()
            .map_err(|_| WorkspaceError::Storage)?;
        let name = format!("{}-{}.zip", self.stem, self.next);
        self.files
            .push(keep(self.media, self.folder, name, "application/zip", &bytes).await?);
        self.next += 1;
        Ok(())
    }
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Write the rows of `from_where` to `parts` as `data/<file>.csv`, going on in
/// `data/<file>-2.csv` when it grows long. How many rows there were.
async fn table(
    tx: &DatabaseTransaction,
    parts: &mut Parts<'_>,
    file: &str,
    columns: &[String],
    from_where: &str,
) -> Result<u64, WorkspaceError> {
    let list: Vec<String> = columns
        .iter()
        .map(|c| format!("{}::text", quoted(c)))
        .collect();
    let header = csv_line(columns.iter().map(|c| Some(c.as_str())));
    tx.execute_unprepared(&format!(
        "DECLARE export_rows NO SCROLL CURSOR FOR \
         SELECT to_jsonb(ARRAY[{}]::text[])::text AS j FROM {from_where}",
        list.join(", ")
    ))
    .await?;
    let (mut rows_seen, mut part, mut out) = (0u64, 1u32, header.clone());
    let named = |part: u32| match part {
        1 => format!("data/{file}.csv"),
        n => format!("data/{file}-{n}.csv"),
    };
    loop {
        let rows = tx
            .query_all(sql(&format!("FETCH {FETCH_ROWS} FROM export_rows"), vec![]))
            .await?;
        for row in &rows {
            let fields: Vec<Option<String>> =
                serde_json::from_str(&row.try_get::<String>("", "j")?)
                    .map_err(|_| WorkspaceError::Storage)?;
            out.push_str(&csv_line(fields.iter().map(Option::as_deref)));
        }
        rows_seen += rows.len() as u64;
        let done = rows.len() < FETCH_ROWS;
        if done || out.len() > TABLE_BYTES {
            if !(done && rows.is_empty() && part > 1) {
                parts.add(&named(part), out.as_bytes()).await?;
            }
            part += 1;
            out = header.clone();
        }
        if done {
            break;
        }
    }
    tx.execute_unprepared("CLOSE export_rows").await?;
    Ok(rows_seen)
}

/// `created >= from AND created < the day after to`, over a trusted column name.
fn between(column: &str, from: Option<NaiveDate>, to: Option<NaiveDate>) -> String {
    let mut parts = Vec::new();
    // Dates print as digits and dashes only.
    if let Some(from) = from {
        parts.push(format!(
            "{column} >= '{from}'::date::timestamp AT TIME ZONE 'UTC'"
        ));
    }
    if let Some(to) = to {
        parts.push(format!(
            "{column} < ('{to}'::date + 1)::timestamp AT TIME ZONE 'UTC'"
        ));
    }
    if parts.is_empty() {
        "TRUE".to_string()
    } else {
        parts.join(" AND ")
    }
}

async fn columns_of(
    tx: &DatabaseTransaction,
    only: Option<&str>,
) -> Result<Vec<(String, String, String)>, WorkspaceError> {
    let rows = tx
        .query_all(sql(
            "SELECT c.table_name::text AS t, c.column_name::text AS c, c.data_type::text AS d \
             FROM information_schema.columns c \
             JOIN information_schema.tables t \
               ON t.table_schema = c.table_schema AND t.table_name = c.table_name \
             WHERE c.table_schema = current_schema() AND t.table_type = 'BASE TABLE' \
               AND ($1::text IS NULL OR c.table_name = $1::text) \
             ORDER BY c.table_name, c.ordinal_position",
            vec![only.map(str::to_string).into()],
        ))
        .await?;
    rows.iter()
        .map(|r| {
            Ok((
                r.try_get("", "t")?,
                r.try_get("", "c")?,
                r.try_get("", "d")?,
            ))
        })
        .collect::<Result<_, sea_orm::DbErr>>()
        .map_err(WorkspaceError::from)
}

/// Tables with their exported columns, and `table.column` for what is hidden.
type Plan = (Vec<(String, Vec<String>)>, Vec<String>);

/// Sort the schema's columns into what is exported and what is not.
pub fn plan(columns: &[(String, String, String)]) -> Plan {
    let (mut tables, mut hidden): Plan = (Vec::new(), Vec::new());
    for (table, column, data_type) in columns {
        if hidden_table(table) {
            continue;
        }
        if tables.last().map(|(name, _)| name) != Some(table) {
            tables.push((table.clone(), Vec::new()));
        }
        if hidden_column(column, data_type) {
            hidden.push(format!("{table}.{column}"));
        } else if let Some((_, kept)) = tables.last_mut() {
            kept.push(column.clone());
        }
    }
    tables.retain(|(_, kept)| !kept.is_empty());
    (tables, hidden)
}

/// What the owner did with people, roles, keys and invitations, and who is in
/// the workspace. These live outside the workspace's own schema.
async fn people(
    registry: &DbRegistry,
    tenant_id: Uuid,
    parts: &mut Parts<'_>,
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
    members: bool,
) -> Result<Value, WorkspaceError> {
    let tx = registry.catalog.begin().await?;
    tx.execute_unprepared("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .await?;
    let names = |list: &[&str]| -> Vec<String> { list.iter().map(|c| c.to_string()).collect() };
    // `tenant_id` is a UUID, which prints as hex and dashes only.
    let mut counts = serde_json::Map::new();
    let log = table(
        &tx,
        parts,
        "access_log",
        &names(&["id", "actor_user_id", "subject_user_id", "action", "detail", "created_at"]),
        &format!(
            "global_catalog.membership_audit WHERE tenant_id = '{tenant_id}'::uuid AND {} ORDER BY id",
            between("created_at", from, to)
        ),
    )
    .await?;
    counts.insert("access_log".into(), json!(log));
    if members {
        let n = table(
            &tx,
            parts,
            "members",
            &names(&[
                "user_id",
                "service_principal_id",
                "role",
                "custom_role_id",
                "granted_scopes",
                "status",
                "created_at",
                "updated_at",
            ]),
            &format!(
                "global_catalog.entity_memberships WHERE entity_id IN (SELECT entity_id \
                 FROM global_catalog.legal_entity_directory WHERE tenant_id = '{tenant_id}'::uuid) \
                 ORDER BY created_at, id"
            ),
        )
        .await?;
        counts.insert("members".into(), json!(n));
        let n = table(
            &tx,
            parts,
            "custom_roles",
            &names(&["id", "name", "description", "capabilities", "extra_scopes", "status", "created_at"]),
            &format!(
                "global_catalog.workspace_roles WHERE tenant_id = '{tenant_id}'::uuid ORDER BY created_at, id"
            ),
        )
        .await?;
        counts.insert("custom_roles".into(), json!(n));
    }
    tx.rollback().await?;
    Ok(Value::Object(counts))
}

/// An export the worker holds the lease of.
struct Job {
    id: Uuid,
    lease: Uuid,
    kind: Kind,
    stage: String,
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
    after: Option<Uuid>,
    document_parts: i32,
    files: Vec<Value>,
    notes: Value,
    requested_at: DateTime<Utc>,
}

async fn claim(tx: &DatabaseTransaction) -> Result<Option<Job>, WorkspaceError> {
    let lease = Uuid::new_v4();
    let Some(row) = tx
        .query_one(sql(
            &format!(
                "UPDATE workspace_exports SET status = 'RUNNING', lease_token = $1::uuid, \
                        lease_until = now() + interval '{LEASE_MINUTES} minutes' \
                 WHERE id = (SELECT id FROM workspace_exports \
                              WHERE status IN ('QUEUED', 'RUNNING') \
                                AND (lease_until IS NULL OR lease_until < now()) \
                              LIMIT 1 FOR UPDATE SKIP LOCKED) \
                 RETURNING id::text AS id, kind, stage, from_date, to_date, \
                           after_document::text AS after_document, document_parts, \
                           files::text AS files, notes::text AS notes, requested_at"
            ),
            vec![lease.to_string().into()],
        ))
        .await?
    else {
        return Ok(None);
    };
    let uuid = |raw: String| Uuid::parse_str(&raw).map_err(|_| WorkspaceError::Storage);
    Ok(Some(Job {
        id: uuid(row.try_get("", "id")?)?,
        lease,
        kind: match row.try_get::<String>("", "kind")?.as_str() {
            "AUDIT" => Kind::Audit,
            _ => Kind::Workspace,
        },
        stage: row.try_get("", "stage")?,
        from: row.try_get("", "from_date")?,
        to: row.try_get("", "to_date")?,
        after: row
            .try_get::<Option<String>>("", "after_document")?
            .map(uuid)
            .transpose()?,
        document_parts: row.try_get("", "document_parts")?,
        files: serde_json::from_str(&row.try_get::<String>("", "files")?).unwrap_or_default(),
        notes: serde_json::from_str(&row.try_get::<String>("", "notes")?).unwrap_or(json!({})),
        requested_at: row.try_get("", "requested_at")?,
    }))
}

fn stem(kind: Kind) -> &'static str {
    match kind {
        Kind::Audit => "audit",
        Kind::Workspace => "books",
    }
}

/// All tables (or the audit log's) in one read-only snapshot, then what is kept
/// about the workspace outside its own schema.
async fn data_step(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    media: &Arc<MediaBackend>,
    folder: &str,
    job: &mut Job,
) -> Result<(), WorkspaceError> {
    let (kind, from, to) = (job.kind, job.from, job.to);
    let (store, place) = (media.clone(), folder.to_string());
    let (files, next, mut notes) = in_workspace(registry, ctx, move |tx| {
        Box::pin(async move {
            tx.execute_unprepared("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                .await?;
            let mut parts = Parts::new(&store, &place, stem(kind), 1);
            let wanted: &[(Option<&str>, &str)] = match kind {
                Kind::Workspace => &[(None, "")],
                Kind::Audit => &[
                    (Some("command_audit_events"), "recorded_at"),
                    (Some("ai_record_events"), "created_at"),
                ],
            };
            let mut counts = serde_json::Map::new();
            let mut hidden = Vec::new();
            for (only, at) in wanted {
                let (tables, left_out) = plan(&columns_of(tx, *only).await?);
                hidden.extend(left_out);
                for (name, columns) in tables {
                    let source = if at.is_empty() {
                        quoted(&name)
                    } else {
                        format!(
                            "{} WHERE {} ORDER BY {at}",
                            quoted(&name),
                            between(at, from, to)
                        )
                    };
                    let rows = table(tx, &mut parts, &name, &columns, &source).await?;
                    counts.insert(name, json!(rows));
                }
            }
            parts.flush().await?;
            Ok((
                parts.files,
                parts.next,
                json!({ "tables": counts, "hidden_columns": hidden }),
            ))
        })
    })
    .await?;
    let mut parts = Parts::new(media, folder, stem(kind), next);
    notes["access"] = people(
        registry,
        ctx.tenant_id(),
        &mut parts,
        from,
        to,
        kind == Kind::Workspace,
    )
    .await?;
    parts.flush().await?;
    job.files = files;
    job.files.append(&mut parts.files);
    job.notes = notes;
    job.stage = match kind {
        Kind::Audit => "MANIFEST",
        Kind::Workspace => "DOCUMENTS",
    }
    .to_string();
    Ok(())
}

struct Document {
    id: Uuid,
    key: String,
    name: Option<String>,
    size: i64,
    redacted: bool,
}

/// The next documents, about one archive of them.
async fn documents_step(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    media: &Arc<MediaBackend>,
    folder: &str,
    job: &mut Job,
) -> Result<(), WorkspaceError> {
    let (after, until) = (job.after, job.requested_at);
    let batch: Vec<Document> = in_workspace(registry, ctx, move |tx| {
        Box::pin(async move {
            let rows = tx
                .query_all(sql(
                    "SELECT m.id::text AS id, m.object_key, m.original_filename, m.size_bytes, \
                            EXISTS (SELECT 1 FROM evidence_objects e \
                                     WHERE e.source_media_object_id = m.id \
                                       AND e.redacted_at IS NOT NULL) \
                            OR EXISTS (SELECT 1 FROM evidence_versions v \
                                         JOIN evidence_objects e ON e.evidence_id = v.evidence_id \
                                        WHERE v.media_object_id = m.id \
                                          AND e.redacted_at IS NOT NULL) AS redacted \
                     FROM media_objects m \
                     WHERE ($1::uuid IS NULL OR m.id > $1::uuid) AND m.created_at <= $2::timestamptz \
                     ORDER BY m.id LIMIT 200",
                    vec![
                        after.map(|id| id.to_string()).into(),
                        until.to_rfc3339().into(),
                    ],
                ))
                .await?;
            rows.iter()
                .map(|r| {
                    Ok(Document {
                        id: Uuid::parse_str(&r.try_get::<String>("", "id")?)
                            .map_err(|_| WorkspaceError::Storage)?,
                        key: r.try_get("", "object_key")?,
                        name: r.try_get("", "original_filename")?,
                        size: r.try_get("", "size_bytes")?,
                        redacted: r.try_get("", "redacted")?,
                    })
                })
                .collect()
        })
    })
    .await?;
    if batch.is_empty() {
        job.stage = "MANIFEST".to_string();
        return Ok(());
    }
    let mut parts = Parts::new(media, folder, "documents", job.document_parts + 1);
    let mut left_out = Vec::new();
    let mut packed = job.notes["documents"].as_u64().unwrap_or(0);
    for document in batch {
        let size = usize::try_from(document.size).unwrap_or(usize::MAX);
        // The next step starts its own archive.
        if !parts.zip.is_empty() && parts.zip.len().saturating_add(size) > PART_BYTES {
            break;
        }
        job.after = Some(document.id);
        if document.redacted {
            left_out.push(json!({ "id": document.id.to_string(), "why": "redacted" }));
            continue;
        }
        let cap = crate::media::backend::max_bytes().unwrap_or(u64::MAX);
        let missing = match media.get(&document.key, cap).await {
            Ok(Some(bytes)) => {
                let name = sanitize_filename(document.name.as_deref().unwrap_or("document"));
                parts
                    .add(&format!("documents/{}-{name}", document.id), &bytes)
                    .await?;
                packed += 1;
                continue;
            }
            Ok(None) => "the file is missing",
            Err(crate::media::MediaBackendError::TooLarge { .. }) => "the file is too large",
            // The store did not answer: the step is tried again.
            Err(_) => return Err(WorkspaceError::Storage),
        };
        left_out.push(json!({ "id": document.id.to_string(), "why": missing }));
    }
    parts.flush().await?;
    job.document_parts = parts.next - 1;
    job.files.append(&mut parts.files);
    job.notes["documents"] = json!(packed);
    if let Some(list) = job.notes["documents_left_out"].as_array_mut() {
        list.append(&mut left_out);
    } else {
        job.notes["documents_left_out"] = json!(left_out);
    }
    Ok(())
}

async fn manifest_step(
    ctx: &ResolvedExecutionContext,
    media: &Arc<MediaBackend>,
    folder: &str,
    job: &mut Job,
) -> Result<(), WorkspaceError> {
    let files: Vec<Value> = job
        .files
        .iter()
        .map(|f| json!({ "name": f["name"], "bytes": f["bytes"], "sha256": f["sha256"] }))
        .collect();
    let mut manifest = json!({
        "workspace_id": ctx.tenant_id().to_string(),
        "kind": match job.kind { Kind::Audit => "audit", Kind::Workspace => "workspace" },
        "from": job.from.map(|d| d.to_string()),
        "to": job.to.map(|d| d.to_string()),
        "requested_at": format_utc_isoformat(job.requested_at),
        "files": files,
        "contents": job.notes,
        "format": "CSV files in UTF-8: amounts are exact decimals, an empty field is a missing \
                   value and \"\" is an empty text. A value that a spreadsheet would run as a \
                   formula, or that starts with ', has one ' added in front. Take one leading ' \
                   off and every value is as stored.",
    });
    if job.kind == Kind::Workspace {
        manifest["left_out_tables"] = SECRET_TABLES
            .iter()
            .map(|(table, why)| json!({ "table": table, "why": why }))
            .collect();
    }
    let bytes = serde_json::to_vec_pretty(&manifest).map_err(|_| WorkspaceError::Storage)?;
    job.files.push(
        keep(
            media,
            folder,
            "manifest.json".to_string(),
            "application/json",
            &bytes,
        )
        .await?,
    );
    job.stage = "DONE".to_string();
    Ok(())
}

/// Remove the files of exports whose week is over.
async fn expire(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    media: &Arc<MediaBackend>,
) -> Result<(), WorkspaceError> {
    let due: Vec<(String, Vec<Value>)> = in_workspace(registry, ctx, |tx| {
        Box::pin(async move {
            let rows = tx
                .query_all(sql(
                    "SELECT id::text AS id, files::text AS files FROM workspace_exports \
                     WHERE (status = 'READY' AND expires_at < now()) \
                        OR (status = 'FAILED' AND files <> '[]'::jsonb) LIMIT 5",
                    vec![],
                ))
                .await?;
            rows.iter()
                .map(|r| {
                    let files: String = r.try_get("", "files")?;
                    Ok((
                        r.try_get("", "id")?,
                        serde_json::from_str(&files).unwrap_or_default(),
                    ))
                })
                .collect()
        })
    })
    .await?;
    for (id, files) in due {
        for file in &files {
            if let Some(key) = file["key"].as_str() {
                media
                    .delete(key)
                    .await
                    .map_err(|_| WorkspaceError::Storage)?;
            }
        }
        in_workspace(registry, ctx, move |tx| {
            Box::pin(async move {
                tx.execute(sql(
                    "UPDATE workspace_exports SET files = '[]'::jsonb, \
                            status = CASE WHEN status = 'READY' THEN 'EXPIRED' ELSE status END \
                     WHERE id = $1::uuid",
                    vec![id.into()],
                ))
                .await?;
                Ok(())
            })
        })
        .await?;
    }
    Ok(())
}

/// Whether [`step`] has anything to do.
pub async fn has_work(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
) -> Result<bool, WorkspaceError> {
    in_workspace(registry, ctx, |tx| {
        Box::pin(async move {
            // Partly migrated workspaces are served too.
            if !crate::finance::documents_out::table_exists(tx, "workspace_exports").await? {
                return Ok(false);
            }
            let row = tx
                .query_one(sql(
                    "SELECT EXISTS (SELECT 1 FROM workspace_exports \
                                     WHERE (status IN ('QUEUED', 'RUNNING') \
                                            AND (lease_until IS NULL OR lease_until < now())) \
                                        OR (status = 'READY' AND expires_at < now()) \
                                        OR (status = 'FAILED' AND files <> '[]'::jsonb)) AS work",
                    vec![],
                ))
                .await?
                .ok_or(WorkspaceError::Storage)?;
            Ok(row.try_get("", "work")?)
        })
    })
    .await
}

/// One step of one export. `true` when something was done.
pub async fn step(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    media: &Arc<MediaBackend>,
) -> Result<bool, WorkspaceError> {
    expire(registry, ctx, media).await?;
    let Some(mut job) =
        in_workspace(registry, ctx, |tx| Box::pin(async move { claim(tx).await })).await?
    else {
        return Ok(false);
    };
    let folder = format!("exports/{}/{}", ctx.tenant_id(), job.id);
    let done = match job.stage.as_str() {
        "DATA" => data_step(registry, ctx, media, &folder, &mut job).await,
        "DOCUMENTS" => documents_step(registry, ctx, media, &folder, &mut job).await,
        _ => manifest_step(ctx, media, &folder, &mut job).await,
    };
    let (id, lease) = (job.id.to_string(), job.lease.to_string());
    let statement = match done {
        Ok(()) => sql(
            &format!(
                "UPDATE workspace_exports SET stage = $3, after_document = $4::uuid, \
                        document_parts = $5, files = $6::jsonb, notes = $7::jsonb, failures = 0, \
                        lease_token = NULL, lease_until = NULL, \
                        status = CASE WHEN $3 = 'DONE' THEN 'READY' ELSE 'RUNNING' END, \
                        ready_at = CASE WHEN $3 = 'DONE' THEN now() END, \
                        expires_at = CASE WHEN $3 = 'DONE' \
                                          THEN now() + interval '{KEEP_DAYS} days' END \
                 WHERE id = $1::uuid AND lease_token = $2::uuid AND status = 'RUNNING'"
            ),
            vec![
                id.into(),
                lease.into(),
                job.stage.clone().into(),
                job.after.map(|id| id.to_string()).into(),
                job.document_parts.into(),
                Value::Array(job.files).to_string().into(),
                job.notes.to_string().into(),
            ],
        ),
        Err(error) => {
            tracing::warn!(%error, export = %job.id, stage = %job.stage, "an export step failed");
            // Tried again after a minute; the fifth failure in a row ends it.
            sql(
                &format!(
                    "UPDATE workspace_exports SET failures = failures + 1, lease_token = NULL, \
                            lease_until = now() + interval '1 minute', \
                            status = CASE WHEN failures + 1 >= {MAX_FAILURES} \
                                          THEN 'FAILED' ELSE 'RUNNING' END, \
                            failure = CASE WHEN failures + 1 >= {MAX_FAILURES} \
                                           THEN 'The files could not be prepared. Ask again.' END \
                     WHERE id = $1::uuid AND lease_token = $2::uuid AND status = 'RUNNING'"
                ),
                vec![id.into(), lease.into()],
            )
        }
    };
    in_workspace(registry, ctx, move |tx| {
        Box::pin(async move {
            tx.execute(statement).await?;
            Ok(())
        })
    })
    .await?;
    Ok(true)
}
