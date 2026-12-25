//! Reading and writing records. Text goes in and out sealed; nothing here logs
//! it. A record is opened with its request and finished once.

use std::time::Duration;

use chrono::{DateTime, Utc};
use sea_orm::{ConnectionTrait, DatabaseTransaction, QueryResult, Value as SqlValue};
use serde_json::{json, Value};
use uuid::Uuid;

use super::{aad, keys, Caller, DataKey, Tokens};
use crate::admin::sql::{self, SqlBuilder};
use crate::auth::TenantContext;
use crate::db::{self, DbRegistry};
use crate::errors::PersistenceError;

/// Where a record lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// In the workspace's own schema.
    Workspace(Uuid),
    /// In the catalog, under the account that made a relayed call.
    Account(Uuid),
}

impl Place {
    /// The kind and id its data key is kept under.
    pub fn scope(self) -> (&'static str, Uuid) {
        match self {
            Place::Workspace(id) => ("WORKSPACE", id),
            Place::Account(id) => ("ACCOUNT", id),
        }
    }

    /// The table, a constant.
    fn table(self) -> &'static str {
        match self {
            Place::Workspace(_) => "ai_call_records",
            Place::Account(_) => "global_catalog.relay_call_records",
        }
    }
}

/// The two texts of a record, sealed apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Request,
    Answer,
}

impl Side {
    pub fn as_str(self) -> &'static str {
        match self {
            Side::Request => "request",
            Side::Answer => "answer",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ending {
    Answered,
    Failed,
    Blocked,
}

impl Ending {
    fn as_str(self) -> &'static str {
        match self {
            Ending::Answered => "ANSWERED",
            Ending::Failed => "FAILED",
            Ending::Blocked => "BLOCKED",
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum RecordError {
    #[error(transparent)]
    Key(#[from] keys::KeyError),
    #[error("text could not be sealed or opened")]
    Crypto,
    #[error(transparent)]
    Storage(#[from] PersistenceError),
}

impl From<sea_orm::DbErr> for RecordError {
    fn from(error: sea_orm::DbErr) -> Self {
        RecordError::Storage(PersistenceError::Storage(error.to_string()))
    }
}

/// A record that was opened and not finished.
pub struct Open {
    pub id: Uuid,
    key: DataKey,
}

/// Run one statement batch where `place` lives.
pub async fn at<T, F>(registry: &DbRegistry, place: Place, work: F) -> Result<T, RecordError>
where
    T: Send + 'static,
    F: for<'c> FnOnce(
            &'c DatabaseTransaction,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<T, RecordError>> + Send + 'c>,
        > + Send,
{
    match place {
        Place::Workspace(tenant) => {
            // Routing needs the workspace only; no person's authority is used.
            let ctx = TenantContext {
                user_id: String::new(),
                tenant_id: tenant.to_string(),
                schema_name: String::new(),
                scopes: Vec::new(),
            };
            let target = db::routing::resolve_target(registry, &ctx).await?;
            db::with_tenant_connection::<T, RecordError, _>(registry, target, work).await
        }
        Place::Account(_) => {
            use sea_orm::TransactionTrait;
            let tx = registry.catalog.begin().await?;
            let done = work(&tx).await?;
            tx.commit().await?;
            Ok(done)
        }
    }
}

fn uuid_value(id: Option<Uuid>) -> SqlValue {
    SqlValue::from(id.map(|id| id.to_string()))
}

fn size(text: &str) -> i64 {
    i64::try_from(text.len()).unwrap_or(i64::MAX)
}

/// Record a request. The call may be sent only once this succeeded.
pub async fn open(
    registry: &DbRegistry,
    place: Place,
    caller: &Caller,
    model: &str,
    request: &Value,
) -> Result<Open, RecordError> {
    let key = keys::data_key(registry, place, true)
        .await?
        .ok_or(RecordError::Crypto)?;
    let id = Uuid::new_v4();
    let text = request.to_string();
    let sealed = key
        .seal(&aad(place, id, Side::Request), &text)
        .map_err(|_| RecordError::Crypto)?;
    let statement = sql::stmt(
        format!(
            "INSERT INTO {} (id, user_id, purpose, run_id, conversation_id, model, \
             request_sealed, request_nonce, request_bytes) \
             VALUES ($1::uuid, $2::uuid, $3, $4::uuid, $5::uuid, $6, $7, $8, $9)",
            place.table()
        ),
        vec![
            SqlValue::from(id.to_string()),
            uuid_value(caller.user_id),
            SqlValue::from(caller.purpose.to_string()),
            uuid_value(caller.run_id),
            uuid_value(caller.conversation_id),
            SqlValue::from(model.chars().take(200).collect::<String>()),
            SqlValue::from(sealed.ciphertext),
            SqlValue::from(sealed.nonce),
            SqlValue::from(size(&text)),
        ],
    );
    at(registry, place, move |tx| {
        Box::pin(async move {
            tx.execute(statement).await?;
            Ok(())
        })
    })
    .await?;
    Ok(Open { id, key })
}

/// Finish a record: how the call ended and, when there is one, its answer.
pub async fn finish(
    registry: &DbRegistry,
    place: Place,
    record: &Open,
    ending: Ending,
    answer: Option<&Value>,
    tokens: Tokens,
) -> Result<(), RecordError> {
    let (sealed, nonce, bytes) = match answer {
        Some(answer) => {
            let text = answer.to_string();
            let sealed = record
                .key
                .seal(&aad(place, record.id, Side::Answer), &text)
                .map_err(|_| RecordError::Crypto)?;
            (
                Some(sealed.ciphertext),
                Some(sealed.nonce),
                Some(size(&text)),
            )
        }
        None => (None, None, None),
    };
    let statement = sql::stmt(
        format!(
            "UPDATE {} SET status = $2, answer_sealed = $3, answer_nonce = $4, \
             answer_bytes = $5, prompt_tokens = $6, completion_tokens = $7, finished_at = now() \
             WHERE id = $1::uuid AND status = 'ASKED'",
            place.table()
        ),
        vec![
            SqlValue::from(record.id.to_string()),
            SqlValue::from(ending.as_str().to_string()),
            SqlValue::from(sealed),
            SqlValue::from(nonce),
            SqlValue::from(bytes),
            SqlValue::from(tokens.prompt.max(0)),
            SqlValue::from(tokens.completion.max(0)),
        ],
    );
    at(registry, place, move |tx| {
        Box::pin(async move {
            tx.execute(statement).await?;
            Ok(())
        })
    })
    .await
}

/// [`finish`], tried three times: the answer is already paid for, so a short
/// database hiccup should not lose it.
pub async fn finish_firmly(
    registry: &DbRegistry,
    place: Place,
    record: &Open,
    ending: Ending,
    answer: &Value,
    tokens: Tokens,
) -> Result<(), RecordError> {
    let mut wait = Duration::from_millis(200);
    for _ in 0..2 {
        match finish(registry, place, record, ending, Some(answer), tokens).await {
            Ok(()) => return Ok(()),
            Err(error) => {
                tracing::warn!(%error, record = %record.id, "recording an AI answer failed; trying again");
                tokio::time::sleep(wait).await;
                wait *= 3;
            }
        }
    }
    finish(registry, place, record, ending, Some(answer), tokens).await
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

/// Everything about a record except its text.
#[derive(Debug, Clone)]
pub struct Entry {
    pub id: Uuid,
    pub at: DateTime<Utc>,
    pub user_id: Option<Uuid>,
    pub purpose: String,
    pub run_id: Option<String>,
    pub conversation_id: Option<String>,
    pub model: String,
    pub status: String,
    pub request_bytes: i64,
    pub answer_bytes: Option<i64>,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub finished_at: Option<DateTime<Utc>>,
}

impl Entry {
    pub fn json(&self) -> Value {
        let iso = crate::render::format_utc_isoformat;
        json!({
            "id": self.id.to_string(),
            "at": iso(self.at),
            "user_id": self.user_id.map(|id| id.to_string()),
            "purpose": self.purpose,
            "run_id": self.run_id,
            "conversation_id": self.conversation_id,
            "model": self.model,
            "status": self.status.to_ascii_lowercase(),
            "request_bytes": self.request_bytes,
            "answer_bytes": self.answer_bytes,
            "prompt_tokens": self.prompt_tokens,
            "completion_tokens": self.completion_tokens,
            "finished_at": self.finished_at.map(iso),
        })
    }
}

/// A record as stored: its entry and its sealed texts.
pub struct Sealed {
    pub entry: Entry,
    request: (Vec<u8>, Vec<u8>),
    answer: Option<(Vec<u8>, Vec<u8>)>,
}

/// A record with its text.
pub struct Opened {
    pub entry: Entry,
    pub request: Value,
    pub answer: Option<Value>,
}

impl Opened {
    pub fn json(&self) -> Value {
        let mut view = self.entry.json();
        view["request"] = self.request.clone();
        view["answer"] = self.answer.clone().unwrap_or(Value::Null);
        view
    }
}

const ENTRY: &str = "r.id::text AS id, r.created_at, r.user_id::text AS user_id, r.purpose, \
     r.run_id::text AS run_id, r.conversation_id::text AS conversation_id, r.model, r.status, \
     r.request_bytes, r.answer_bytes, r.prompt_tokens, r.completion_tokens, r.finished_at";
const TEXTS: &str = ", r.request_sealed, r.request_nonce, r.answer_sealed, r.answer_nonce";

fn uuid_of(raw: Option<String>) -> Option<Uuid> {
    raw.and_then(|raw| Uuid::parse_str(&raw).ok())
}

fn entry(row: &QueryResult) -> Result<Entry, sea_orm::DbErr> {
    let id: String = row.try_get("", "id")?;
    Ok(Entry {
        id: Uuid::parse_str(&id).map_err(|e| sea_orm::DbErr::Custom(e.to_string()))?,
        at: row.try_get("", "created_at")?,
        user_id: uuid_of(row.try_get("", "user_id")?),
        purpose: row.try_get("", "purpose")?,
        run_id: row.try_get("", "run_id")?,
        conversation_id: row.try_get("", "conversation_id")?,
        model: row.try_get("", "model")?,
        status: row.try_get("", "status")?,
        request_bytes: row.try_get("", "request_bytes")?,
        answer_bytes: row.try_get("", "answer_bytes")?,
        prompt_tokens: row.try_get("", "prompt_tokens")?,
        completion_tokens: row.try_get("", "completion_tokens")?,
        finished_at: row.try_get("", "finished_at")?,
    })
}

fn sealed(row: &QueryResult) -> Result<Sealed, sea_orm::DbErr> {
    let answer: Option<Vec<u8>> = row.try_get("", "answer_sealed")?;
    let answer_nonce: Option<Vec<u8>> = row.try_get("", "answer_nonce")?;
    Ok(Sealed {
        entry: entry(row)?,
        request: (
            row.try_get("", "request_sealed")?,
            row.try_get("", "request_nonce")?,
        ),
        answer: answer.zip(answer_nonce),
    })
}

/// What a page of records is narrowed to.
#[derive(Debug, Clone, Default)]
pub struct Filter {
    /// Only this person's records.
    pub user_id: Option<Uuid>,
    pub purpose: Option<String>,
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
}

fn select(
    place: Place,
    texts: bool,
    filter: &Filter,
    limit: i64,
    after: Option<&(DateTime<Utc>, Uuid)>,
) -> sea_orm::Statement {
    let mut builder = SqlBuilder::new(format!(
        "SELECT {ENTRY}{} FROM {} r",
        if texts { TEXTS } else { "" },
        place.table()
    ));
    if let Some(user) = filter.user_id {
        let p = builder.bind(user.to_string());
        builder.cond(format!("r.user_id = {p}::uuid"));
    }
    if let Some(purpose) = &filter.purpose {
        let p = builder.bind(purpose.clone());
        builder.cond(format!("r.purpose = {p}"));
    }
    if let Some(from) = filter.from {
        let p = builder.bind(sql::ts_param(from));
        builder.cond(format!("r.created_at >= {p}::timestamptz"));
    }
    if let Some(to) = filter.to {
        let p = builder.bind(sql::ts_param(to));
        builder.cond(format!("r.created_at < {p}::timestamptz"));
    }
    builder.after("r.created_at", "r.id", after);
    builder.finish(&format!(
        "ORDER BY r.created_at DESC, r.id DESC LIMIT {limit}"
    ))
}

/// Records without their text, newest first.
pub async fn list(
    tx: &DatabaseTransaction,
    place: Place,
    filter: &Filter,
    limit: i64,
    after: Option<&(DateTime<Utc>, Uuid)>,
) -> Result<Vec<Entry>, RecordError> {
    let rows = tx
        .query_all(select(place, false, filter, limit, after))
        .await?;
    Ok(rows.iter().map(entry).collect::<Result<_, _>>()?)
}

/// Records with their sealed text, newest first.
pub async fn list_sealed(
    tx: &DatabaseTransaction,
    place: Place,
    filter: &Filter,
    limit: i64,
    after: Option<&(DateTime<Utc>, Uuid)>,
) -> Result<Vec<Sealed>, RecordError> {
    let rows = tx
        .query_all(select(place, true, filter, limit, after))
        .await?;
    Ok(rows.iter().map(sealed).collect::<Result<_, _>>()?)
}

/// One record with its sealed text.
pub async fn get_sealed(
    tx: &DatabaseTransaction,
    place: Place,
    id: Uuid,
) -> Result<Option<Sealed>, RecordError> {
    let row = tx
        .query_one(sql::stmt(
            format!(
                "SELECT {ENTRY}{TEXTS} FROM {} r WHERE r.id = $1::uuid",
                place.table()
            ),
            vec![SqlValue::from(id.to_string())],
        ))
        .await?;
    Ok(row.as_ref().map(sealed).transpose()?)
}

/// Open a record's text with the key of the place it lives in.
pub fn unseal(key: &DataKey, place: Place, record: Sealed) -> Result<Opened, RecordError> {
    let id = record.entry.id;
    let open = |side: Side, sealed: &(Vec<u8>, Vec<u8>)| -> Result<Value, RecordError> {
        let text = key
            .open(&aad(place, id, side), &sealed.0, &sealed.1)
            .map_err(|_| RecordError::Crypto)?;
        serde_json::from_str(text.expose()).map_err(|_| RecordError::Crypto)
    };
    Ok(Opened {
        request: open(Side::Request, &record.request)?,
        answer: record
            .answer
            .as_ref()
            .map(|sealed| open(Side::Answer, sealed))
            .transpose()?,
        entry: record.entry,
    })
}

// ---------------------------------------------------------------------------
// The workspace's own log of who touched its records
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub enum Actor {
    Person(Uuid),
    Operator(Uuid),
    System,
}

/// Write one event in the caller's transaction in the workspace's schema.
pub async fn event(
    tx: &DatabaseTransaction,
    actor: Actor,
    action: &'static str,
    record: Option<Uuid>,
    detail: Value,
) -> Result<(), RecordError> {
    let (kind, id) = match actor {
        Actor::Person(id) => ("PERSON", Some(id)),
        Actor::Operator(id) => ("OPERATOR", Some(id)),
        Actor::System => ("SYSTEM", None),
    };
    tx.execute(sql::stmt(
        "INSERT INTO ai_record_events (id, actor_kind, actor_id, action, record_id, detail) \
         VALUES ($1::uuid, $2, $3::uuid, $4, $5::uuid, $6::jsonb)",
        vec![
            SqlValue::from(Uuid::new_v4().to_string()),
            SqlValue::from(kind.to_string()),
            uuid_value(id),
            SqlValue::from(action.to_string()),
            uuid_value(record),
            SqlValue::from(detail.to_string()),
        ],
    ))
    .await?;
    Ok(())
}
