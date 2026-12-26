//! Imports, their files, what was read and what a person chose.
//!
//! Every change locks the import, is refused while it is being posted or
//! undone, moves its version (which an approved plan is bound to), and is
//! written to the workspace's audit log. No accounting table is touched here.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, NaiveDate, Utc};
use sea_orm::{ConnectionTrait, DatabaseTransaction, DbErr, QueryResult};
use serde_json::{json, Value};
use uuid::Uuid;

use super::plan::{self, AccountChoice, Books, KnownParty, PartyChoice, Plan};
use super::table::{self, Settings};
use super::{Role, Source, MAX_FILES};
use crate::db::DbRegistry;
use crate::enterprise::{in_workspace, log};
use crate::finance::accounts::chart_plan;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::error::CommandError;
use crate::finance::commercial::master_data::types::AccountRole;
use crate::finance::setup::opening::{self, ChartAccount};
use crate::render::format_utc_isoformat;
use crate::workspaces::{sql, WorkspaceError};

pub const OP_CREATE: &str = "setup.import.create";
pub const OP_FILE_ADD: &str = "setup.import.file_add";
pub const OP_FILE_SET: &str = "setup.import.file_set";
pub const OP_FILE_REMOVE: &str = "setup.import.file_remove";
pub const OP_CHOOSE: &str = "setup.import.choose";
pub const OP_ASK_POST: &str = "setup.import.ask_post";
pub const OP_ASK_REVERSE: &str = "setup.import.ask_reverse";
pub const OP_DISCARD: &str = "setup.import.discard";

/// The state as it is: a batch undone from the opening-balances screen is an
/// import undone.
const STATE: &str = "CASE WHEN i.state = 'POSTED' AND b.status = 'REVERSED' \
     THEN 'REVERSED' ELSE i.state END";

/// An import as the worker and the planner need it.
#[derive(Debug, Clone)]
pub struct Import {
    pub id: Uuid,
    pub book_id: Uuid,
    pub as_of: NaiveDate,
    pub state: String,
    pub version: i32,
    pub batch_id: Option<Uuid>,
}

fn import(row: &QueryResult) -> Result<Import, DbErr> {
    Ok(Import {
        id: row.try_get("", "import_id")?,
        book_id: row.try_get("", "book_id")?,
        as_of: row.try_get("", "as_of_date")?,
        state: row.try_get("", "state")?,
        version: row.try_get("", "version")?,
        batch_id: row.try_get("", "batch_id")?,
    })
}

/// The import, locked until the transaction ends.
pub async fn locked(tx: &DatabaseTransaction, id: Uuid) -> Result<Option<Import>, DbErr> {
    tx.query_one(sql(
        &format!(
            "SELECT i.import_id, i.book_id, i.as_of_date, {STATE} AS state, i.version, i.batch_id \
             FROM client_imports i LEFT JOIN opening_batches b ON b.batch_id = i.batch_id \
             WHERE i.import_id = $1 FOR UPDATE OF i"
        ),
        vec![id.into()],
    ))
    .await?
    .as_ref()
    .map(import)
    .transpose()
}

const BUSY: WorkspaceError =
    WorkspaceError::Conflict("this import is being posted or undone; wait until it is done");
const POSTED: WorkspaceError =
    WorkspaceError::Conflict("this import is posted; undo it before changing it");

/// Lock the import for a change by a person and move its version.
async fn change(tx: &DatabaseTransaction, id: Uuid) -> Result<Import, WorkspaceError> {
    let found = locked(tx, id).await?.ok_or(WorkspaceError::NotFound)?;
    match found.state.as_str() {
        "OPEN" | "REVERSED" => {}
        "POSTED" => return Err(POSTED),
        "DISCARDED" => return Err(WorkspaceError::Conflict("this import was discarded")),
        _ => return Err(BUSY),
    }
    tx.execute(sql(
        "UPDATE client_imports SET state = 'OPEN', version = version + 1, problem = NULL, \
                plan_digest = NULL, updated_at = NOW() WHERE import_id = $1",
        vec![id.into()],
    ))
    .await?;
    Ok(found)
}

fn time(row: &QueryResult, column: &str) -> Result<String, DbErr> {
    Ok(format_utc_isoformat(
        row.try_get::<DateTime<Utc>>("", column)?,
    ))
}

fn parsed(row: &QueryResult, column: &str) -> Result<Value, DbErr> {
    let text: String = row.try_get("", column)?;
    serde_json::from_str(&text).map_err(|e| DbErr::Custom(format!("{column}:{e}")))
}

fn head(row: &QueryResult) -> Result<Value, DbErr> {
    Ok(json!({
        "id": row.try_get::<Uuid>("", "import_id")?.to_string(),
        "source": row.try_get::<String>("", "source")?.to_ascii_lowercase(),
        "as_of_date": row.try_get::<NaiveDate>("", "as_of_date")?.to_string(),
        "state": row.try_get::<String>("", "state")?.to_ascii_lowercase(),
        "problem": row.try_get::<Option<String>>("", "problem")?,
        "batch_id": row.try_get::<Option<Uuid>>("", "batch_id")?.map(|id| id.to_string()),
        "files": row.try_get::<i64>("", "files")?,
        "created_at": time(row, "created_at")?,
        "updated_at": time(row, "updated_at")?,
    }))
}

fn head_sql(rest: &str) -> String {
    format!(
        "SELECT i.import_id, i.source, i.as_of_date, {STATE} AS state, i.problem, i.batch_id, \
                (SELECT count(*)::bigint FROM client_import_files f \
                  WHERE f.import_id = i.import_id) AS files, i.created_at, i.updated_at \
         FROM client_imports i LEFT JOIN opening_batches b ON b.batch_id = i.batch_id {rest}"
    )
}

fn file(row: &QueryResult) -> Result<Value, DbErr> {
    let role: String = row.try_get("", "role")?;
    let fields = Role::parse(&role).map(table::fields).unwrap_or_default();
    Ok(json!({
        "id": row.try_get::<Uuid>("", "file_id")?.to_string(),
        "name": row.try_get::<String>("", "name")?,
        "role": role.to_ascii_lowercase(),
        "state": row.try_get::<String>("", "state")?.to_ascii_lowercase(),
        "confirmed": row.try_get::<bool>("", "confirmed")?,
        "rows": row.try_get::<i32>("", "row_count")?,
        // What a screen needs to let a person confirm the columns.
        "fields": fields,
        "layout": parsed(row, "layout")?,
        "settings": parsed(row, "settings")?,
        "problems": parsed(row, "problems")?,
        "skipped": parsed(row, "skipped")?,
    }))
}

pub async fn view(tx: &DatabaseTransaction, id: Uuid) -> Result<Value, WorkspaceError> {
    let row = tx
        .query_one(sql(&head_sql("WHERE i.import_id = $1"), vec![id.into()]))
        .await?
        .ok_or(WorkspaceError::NotFound)?;
    let mut out = head(&row)?;
    let files = tx
        .query_all(sql(
            "SELECT file_id, name, role, state, confirmed, row_count, layout::text AS layout, \
                    settings::text AS settings, problems::text AS problems, \
                    skipped::text AS skipped \
             FROM client_import_files WHERE import_id = $1 ORDER BY created_at, file_id",
            vec![id.into()],
        ))
        .await?;
    out["files"] = files
        .iter()
        .map(file)
        .collect::<Result<Vec<_>, _>>()?
        .into();
    Ok(out)
}

pub async fn list(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
) -> Result<Vec<Value>, WorkspaceError> {
    in_workspace(registry, ctx, |tx| {
        Box::pin(async move {
            let rows = tx
                .query_all(sql(
                    &head_sql("ORDER BY i.created_at DESC, i.import_id LIMIT 50"),
                    vec![],
                ))
                .await?;
            Ok(rows.iter().map(head).collect::<Result<_, _>>()?)
        })
    })
    .await
}

pub async fn read(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    id: Uuid,
) -> Result<Value, WorkspaceError> {
    in_workspace(registry, ctx, move |tx| {
        Box::pin(async move { view(tx, id).await })
    })
    .await
}

pub async fn create(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    source: Source,
    as_of: NaiveDate,
) -> Result<Value, WorkspaceError> {
    let book = ctx
        .book_id()
        .ok_or(WorkspaceError::Invalid("choose a book first"))?;
    let who = ctx.clone();
    in_workspace(registry, ctx, move |tx| {
        Box::pin(async move {
            let id = Uuid::new_v4();
            tx.execute(sql(
                "INSERT INTO client_imports \
                 (import_id, entity_id, book_id, source, as_of_date, created_by) \
                 VALUES ($1, $2, $3, $4, $5, $6)",
                vec![
                    id.into(),
                    who.entity_id().into(),
                    book.into(),
                    source.as_str().into(),
                    as_of.into(),
                    who.principal().id().into(),
                ],
            ))
            .await?;
            let made = view(tx, id).await?;
            log(tx, &who, OP_CREATE, made.clone()).await?;
            Ok(made)
        })
    })
    .await
}

/// Add an uploaded document. The same file twice for one purpose is one file.
pub async fn add_file(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    id: Uuid,
    media: Uuid,
    role: Role,
) -> Result<Value, WorkspaceError> {
    let who = ctx.clone();
    in_workspace(registry, ctx, move |tx| {
        Box::pin(async move {
            change(tx, id).await?;
            let uploaded = tx
                .query_one(sql(
                    "SELECT checksum_sha256, COALESCE(original_filename, 'file') AS name \
                     FROM media_objects WHERE id = $1",
                    vec![media.into()],
                ))
                .await?
                .ok_or(WorkspaceError::Invalid("upload the file first"))?;
            let count: i64 = tx
                .query_one(sql(
                    "SELECT count(*)::bigint AS n FROM client_import_files WHERE import_id = $1",
                    vec![id.into()],
                ))
                .await?
                .map(|row| row.try_get("", "n"))
                .transpose()?
                .unwrap_or(0);
            if count >= MAX_FILES {
                return Err(WorkspaceError::Conflict("an import takes 20 files"));
            }
            let name: String = uploaded.try_get("", "name")?;
            tx.execute(sql(
                "INSERT INTO client_import_files \
                 (file_id, import_id, media_object_id, checksum, name, role) \
                 VALUES ($1, $2, $3, $4, $5, $6) \
                 ON CONFLICT (import_id, checksum, role) DO NOTHING",
                vec![
                    Uuid::new_v4().into(),
                    id.into(),
                    media.into(),
                    uploaded.try_get::<String>("", "checksum_sha256")?.into(),
                    name.chars().take(255).collect::<String>().into(),
                    role.as_str().into(),
                ],
            ))
            .await?;
            log(
                tx,
                &who,
                OP_FILE_ADD,
                json!({ "import_id": id.to_string(), "file": name, "role": role.as_str() }),
            )
            .await?;
            view(tx, id).await
        })
    })
    .await
}

/// Set how a file is read, and whether a person confirms it. It is read again.
pub async fn set_file(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    id: Uuid,
    file: Uuid,
    settings: Settings,
    confirmed: bool,
) -> Result<Value, WorkspaceError> {
    let who = ctx.clone();
    in_workspace(registry, ctx, move |tx| {
        Box::pin(async move {
            change(tx, id).await?;
            let row = tx
                .query_one(sql(
                    "SELECT role FROM client_import_files WHERE file_id = $1 AND import_id = $2",
                    vec![file.into(), id.into()],
                ))
                .await?
                .ok_or(WorkspaceError::NotFound)?;
            let role =
                Role::parse(&row.try_get::<String>("", "role")?).ok_or(WorkspaceError::Storage)?;
            let allowed: BTreeSet<_> = table::fields(role).into_iter().collect();
            if settings
                .columns
                .keys()
                .any(|field| !allowed.contains(field))
            {
                return Err(WorkspaceError::Invalid(
                    "this kind of file does not have that column",
                ));
            }
            let distinct: BTreeSet<_> = settings.columns.values().collect();
            if distinct.len() != settings.columns.len() {
                return Err(WorkspaceError::Invalid(
                    "one column cannot be used for two things",
                ));
            }
            if confirmed {
                if let Some(first) = table::missing(role, &settings.columns).into_iter().next() {
                    return Err(WorkspaceError::Invalid(first));
                }
            }
            let settings = serde_json::to_value(&settings).map_err(|_| WorkspaceError::Storage)?;
            tx.execute(sql(
                "UPDATE client_import_files SET settings = $2::jsonb, confirmed = $3, \
                        state = 'WAITING', attempts = 0, lease_until = NULL \
                  WHERE file_id = $1",
                vec![file.into(), settings.to_string().into(), confirmed.into()],
            ))
            .await?;
            log(
                tx,
                &who,
                OP_FILE_SET,
                json!({
                    "import_id": id.to_string(), "file_id": file.to_string(),
                    "settings": settings, "confirmed": confirmed,
                }),
            )
            .await?;
            view(tx, id).await
        })
    })
    .await
}

pub async fn remove_file(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    id: Uuid,
    file: Uuid,
) -> Result<Value, WorkspaceError> {
    let who = ctx.clone();
    in_workspace(registry, ctx, move |tx| {
        Box::pin(async move {
            change(tx, id).await?;
            let done = tx
                .execute(sql(
                    "DELETE FROM client_import_files WHERE file_id = $1 AND import_id = $2",
                    vec![file.into(), id.into()],
                ))
                .await?;
            if done.rows_affected() == 0 {
                return Err(WorkspaceError::NotFound);
            }
            log(
                tx,
                &who,
                OP_FILE_REMOVE,
                json!({ "import_id": id.to_string(), "file_id": file.to_string() }),
            )
            .await?;
            view(tx, id).await
        })
    })
    .await
}

/// What a person decides in one go: `None` forgets an earlier decision.
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Choices {
    #[serde(default)]
    pub accounts: BTreeMap<String, Option<AccountChoice>>,
    #[serde(default)]
    pub contacts: BTreeMap<String, Option<PartyChoice>>,
}

const MAX_CHOICES: usize = 2_000;

pub async fn choose(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    id: Uuid,
    choices: Choices,
) -> Result<(), WorkspaceError> {
    if choices.accounts.len() + choices.contacts.len() > MAX_CHOICES {
        return Err(WorkspaceError::Invalid(
            "send at most 2000 choices at a time",
        ));
    }
    let encode = |value: Option<Value>| value.map(|v| v.to_string());
    let mut rows: Vec<(&'static str, String, Option<String>)> = Vec::new();
    for (key, choice) in &choices.accounts {
        let value = choice.as_ref().map(serde_json::to_value).transpose();
        rows.push((
            "ACCOUNT",
            key.clone(),
            encode(value.map_err(|_| WorkspaceError::Storage)?),
        ));
    }
    for (key, choice) in &choices.contacts {
        let value = choice.as_ref().map(serde_json::to_value).transpose();
        rows.push((
            "PARTY",
            key.clone(),
            encode(value.map_err(|_| WorkspaceError::Storage)?),
        ));
    }
    if rows
        .iter()
        .any(|(_, key, _)| key.is_empty() || key.chars().count() > 300)
    {
        return Err(WorkspaceError::Invalid("a choice needs the key it is for"));
    }
    let who = ctx.clone();
    in_workspace(registry, ctx, move |tx| {
        Box::pin(async move {
            change(tx, id).await?;
            let detail: Vec<Value> = rows
                .iter()
                .map(|(kind, key, choice)| json!([kind, key, choice]))
                .collect();
            for (kind, key, choice) in rows {
                let statement = match choice {
                    Some(choice) => sql(
                        "INSERT INTO client_import_choices \
                         (import_id, kind, source_key, choice, chosen_by) \
                         VALUES ($1, $2, $3, $4::jsonb, $5) \
                         ON CONFLICT (import_id, kind, source_key) DO UPDATE \
                         SET choice = EXCLUDED.choice, chosen_by = EXCLUDED.chosen_by, \
                             chosen_at = NOW()",
                        vec![
                            id.into(),
                            kind.into(),
                            key.into(),
                            choice.into(),
                            who.principal().id().into(),
                        ],
                    ),
                    None => sql(
                        "DELETE FROM client_import_choices \
                         WHERE import_id = $1 AND kind = $2 AND source_key = $3",
                        vec![id.into(), kind.into(), key.into()],
                    ),
                };
                tx.execute(statement).await?;
            }
            log(
                tx,
                &who,
                OP_CHOOSE,
                json!({ "import_id": id.to_string(), "choices": detail }),
            )
            .await
        })
    })
    .await
}

pub async fn discard(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    id: Uuid,
) -> Result<(), WorkspaceError> {
    let who = ctx.clone();
    in_workspace(registry, ctx, move |tx| {
        Box::pin(async move {
            change(tx, id).await?;
            tx.execute(sql(
                "UPDATE client_imports SET state = 'DISCARDED' WHERE import_id = $1",
                vec![id.into()],
            ))
            .await?;
            log(tx, &who, OP_DISCARD, json!({ "import_id": id.to_string() })).await
        })
    })
    .await
}

/// Approve the plan with this digest: the worker posts it.
pub async fn ask_post(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    id: Uuid,
    digest: String,
) -> Result<Value, WorkspaceError> {
    let who = ctx.clone();
    in_workspace(registry, ctx, move |tx| {
        Box::pin(async move {
            let found = change(tx, id).await?;
            let plan = planned(tx, &who, &found)
                .await
                .map_err(|_| WorkspaceError::Storage)?;
            if !plan.can_post() {
                return Err(WorkspaceError::Conflict(
                    "the review still has problems to fix",
                ));
            }
            if plan.digest() != digest {
                return Err(WorkspaceError::Conflict(
                    "the import or the books changed since this review; review it again",
                ));
            }
            tx.execute(sql(
                "UPDATE client_imports SET state = 'POSTING', plan_digest = $2, asked_by = $3, \
                        lease_until = NULL WHERE import_id = $1",
                vec![
                    id.into(),
                    digest.clone().into(),
                    who.principal().id().into(),
                ],
            ))
            .await?;
            log(
                tx,
                &who,
                OP_ASK_POST,
                json!({ "import_id": id.to_string(), "plan_digest": digest }),
            )
            .await?;
            view(tx, id).await
        })
    })
    .await
}

/// Ask for a posted import to be undone: the worker does it.
pub async fn ask_reverse(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    id: Uuid,
    reason: String,
) -> Result<Value, WorkspaceError> {
    let reason = reason.trim().to_string();
    if reason.is_empty() || reason.chars().count() > 500 {
        return Err(WorkspaceError::Invalid(
            "a reason of 1 to 500 characters is needed",
        ));
    }
    let who = ctx.clone();
    in_workspace(registry, ctx, move |tx| {
        Box::pin(async move {
            let found = locked(tx, id).await?.ok_or(WorkspaceError::NotFound)?;
            match found.state.as_str() {
                "POSTED" => {}
                "POSTING" | "REVERSING" => return Err(BUSY),
                _ => return Err(WorkspaceError::Conflict("this import is not posted")),
            }
            tx.execute(sql(
                "UPDATE client_imports SET state = 'REVERSING', version = version + 1, \
                        problem = NULL, asked_by = $2, asked_reason = $3, lease_until = NULL, \
                        updated_at = NOW() WHERE import_id = $1",
                vec![
                    id.into(),
                    who.principal().id().into(),
                    reason.clone().into(),
                ],
            ))
            .await?;
            log(
                tx,
                &who,
                OP_ASK_REVERSE,
                json!({ "import_id": id.to_string(), "reason": reason }),
            )
            .await?;
            view(tx, id).await
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// The plan over what is stored
// ---------------------------------------------------------------------------

/// The books as they are, for the planner.
async fn books(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    book_id: Uuid,
    as_of: NaiveDate,
) -> Result<Books, CommandError> {
    let accounts = chart_plan::load_existing(tx).await?;
    let mut inactive = BTreeSet::new();
    for row in tx
        .query_all(sql(
            "SELECT account_number FROM chart_of_accounts WHERE COALESCE(is_active, TRUE) = FALSE",
            vec![],
        ))
        .await?
    {
        inactive.insert(row.try_get("", "account_number")?);
    }
    let mut parties = Vec::new();
    for row in tx
        .query_all(sql(
            "SELECT p.party_id, p.display_name, \
                    COALESCE((SELECT array_agg(t.identity_value ORDER BY t.identity_value) \
                                FROM party_tax_identities t WHERE t.party_id = p.party_id), \
                             ARRAY[]::varchar[])::text[] AS tax_numbers, \
                    EXISTS (SELECT 1 FROM party_roles r WHERE r.party_id = p.party_id \
                             AND r.role = 'CUSTOMER' AND r.closed_at IS NULL) AS customer, \
                    EXISTS (SELECT 1 FROM party_roles r WHERE r.party_id = p.party_id \
                             AND r.role = 'VENDOR' AND r.closed_at IS NULL) AS vendor \
             FROM parties p WHERE p.entity_id = $1 AND p.status = 'ACTIVE' ORDER BY p.party_id",
            vec![ctx.entity_id().into()],
        ))
        .await?
    {
        parties.push(KnownParty {
            id: row.try_get("", "party_id")?,
            name: row.try_get("", "display_name")?,
            tax_numbers: row.try_get("", "tax_numbers")?,
            customer: row.try_get("", "customer")?,
            vendor: row.try_get("", "vendor")?,
        });
    }
    let currency = opening::functional_currency(tx, ctx.entity_id()).await?;
    let chart: Vec<ChartAccount> = accounts
        .iter()
        .map(|a| ChartAccount {
            id: a.id,
            number: a.number.clone(),
            name: a.name.clone(),
            active: !inactive.contains(&a.number),
        })
        .collect();
    let period_open = tx
        .query_one(sql(
            "SELECT state FROM fiscal_periods \
             WHERE book_id = $1 AND start_date <= $2 AND end_date > $2 LIMIT 1",
            vec![book_id.into(), as_of.into()],
        ))
        .await?
        .map(|row| row.try_get::<String>("", "state"))
        .transpose()?
        .map(|state| state == "OPEN");
    let role = |role| opening::role_number(tx, book_id, role, &currency, &chart);
    Ok(Books {
        receivable_control: role(AccountRole::ArControl).await?,
        payable_control: role(AccountRole::ApControl).await?,
        customer_advance: role(AccountRole::CustomerAdvance).await?,
        vendor_advance: role(AccountRole::VendorAdvance).await?,
        clearing: opening::clearing_number(&chart),
        period_open,
        already_posted: opening::posted_batch(tx, book_id).await?.is_some(),
        accounts,
        inactive,
        parties,
        currency,
    })
}

/// The plan for an import as everything stands in this transaction, with the
/// books it was made against.
pub async fn planned_with_books(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    import: &Import,
) -> Result<(Plan, Books), CommandError> {
    let broken = |what: &str| CommandError::dependency(format!("import_{what}_decode"));
    let mut unready = Vec::new();
    let files = tx
        .query_all(sql(
            "SELECT name, state, confirmed FROM client_import_files WHERE import_id = $1 \
             ORDER BY created_at, file_id",
            vec![import.id.into()],
        ))
        .await?;
    if files.is_empty() {
        unready.push("Add the files exported from the other product.".to_string());
    }
    for row in &files {
        let name: String = row.try_get("", "name")?;
        match row.try_get::<String>("", "state")?.as_str() {
            "READ" if row.try_get::<bool>("", "confirmed")? => {}
            "READ" => unready.push(format!("{name}: check how it was read and confirm it.")),
            "FAILED" => unready.push(format!("{name}: it could not be read. Fix or remove it.")),
            _ => unready.push(format!("{name}: it is still being read.")),
        }
    }
    let mut rows = Vec::new();
    for row in tx
        .query_all(sql(
            "SELECT r.data::text AS data FROM client_import_rows r \
             JOIN client_import_files f ON f.file_id = r.file_id \
             WHERE f.import_id = $1 ORDER BY f.created_at, f.file_id, r.ordinal",
            vec![import.id.into()],
        ))
        .await?
    {
        let text: String = row.try_get("", "data")?;
        rows.push(serde_json::from_str(&text).map_err(|_| broken("row"))?);
    }
    let (mut accounts, mut parties) = (BTreeMap::new(), BTreeMap::new());
    for row in tx
        .query_all(sql(
            "SELECT kind, source_key, choice::text AS choice FROM client_import_choices \
             WHERE import_id = $1",
            vec![import.id.into()],
        ))
        .await?
    {
        let key: String = row.try_get("", "source_key")?;
        let choice: String = row.try_get("", "choice")?;
        if row.try_get::<String>("", "kind")? == "ACCOUNT" {
            accounts.insert(
                key,
                serde_json::from_str(&choice).map_err(|_| broken("choice"))?,
            );
        } else {
            parties.insert(
                key,
                serde_json::from_str(&choice).map_err(|_| broken("choice"))?,
            );
        }
    }
    let books = books(tx, ctx, import.book_id, import.as_of).await?;
    let mut plan = plan::plan(
        &plan::Input {
            as_of: import.as_of,
            rows,
            accounts,
            parties,
        },
        &books,
    );
    // Not confirmed means not usable, whatever the numbers say.
    unready.append(&mut plan.problems);
    plan.problems = unready;
    Ok((plan, books))
}

async fn planned(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    import: &Import,
) -> Result<Plan, CommandError> {
    Ok(planned_with_books(tx, ctx, import).await?.0)
}

/// The plan for a screen. Writes nothing.
pub async fn review(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    id: Uuid,
) -> Result<Plan, WorkspaceError> {
    let who = ctx.clone();
    in_workspace(registry, ctx, move |tx| {
        Box::pin(async move {
            tx.execute_unprepared("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                .await?;
            let row = tx
                .query_one(sql(
                    "SELECT import_id, book_id, as_of_date, state, version, batch_id \
                     FROM client_imports WHERE import_id = $1",
                    vec![id.into()],
                ))
                .await?
                .ok_or(WorkspaceError::NotFound)?;
            planned(tx, &who, &import(&row)?).await.map_err(|error| {
                tracing::error!(reason = %error.reason(), "an import could not be planned");
                WorkspaceError::Storage
            })
        })
    })
    .await
}
