//! Signed outbound webhooks.
//!
//! A database trigger (`m20261225_000454_webhooks.sql`) queues a delivery in the
//! transaction of the command that caused it. The worker lane [`deliver_due`]
//! makes the body from the command's receipt, signs it and sends it through
//! `admin::net`: https, port 443, public addresses only, pinned, no redirects.
//! Sending happens beside the worker's pass ([`Courier`]), so a slow address
//! holds up nothing but its own workspace's next batch, and that for at most
//! [`ATTEMPT`].
//! The body names what changed by id only; the receiver reads the rest with an
//! API key, so nothing about the books leaves by this road.

use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use chrono::{DateTime, Duration, Utc};
use hmac::{Hmac, Mac};
use sea_orm::{ConnectionTrait, DatabaseTransaction, QueryResult};
use serde_json::{json, Value};
use sha2::Sha256;
use uuid::Uuid;

use super::{clean_note, in_workspace, log};
use crate::admin::net;
use crate::admin::page;
use crate::ai_records::{keys, Place};
use crate::copilot::web::parse_public_url;
use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::render::format_utc_isoformat;
use crate::workspaces::{sql, WorkspaceError};

/// An event a workspace can ask for, and the commands that cause it.
#[derive(Debug)]
pub struct Event {
    pub name: &'static str,
    pub words: &'static str,
    pub operations: &'static [&'static str],
}

const fn event(
    name: &'static str,
    words: &'static str,
    operations: &'static [&'static str],
) -> Event {
    Event {
        name,
        words,
        operations,
    }
}

pub const EVENTS: &[Event] = &[
    event(
        "document.issued",
        "An invoice, bill or other document was issued",
        &["commercial.document.issue"],
    ),
    event(
        "document.corrected",
        "An issued document was corrected",
        &[
            "commercial.document.correct",
            "commercial.document.cancel_replace",
        ],
    ),
    event(
        "document.voided",
        "An issued document was voided",
        &["commercial.document.void"],
    ),
    event(
        "bill.posted",
        "A bill was posted to the books",
        &["payables.bill.post"],
    ),
    event(
        "receipt.recorded",
        "Money received was recorded",
        &["payments.receipt.record"],
    ),
    event(
        "payment.recorded",
        "Money paid was recorded",
        &["payments.payment.record"],
    ),
    event(
        "payment.released",
        "A payment was released, alone or in a bank file",
        &["payments.release", "payments.run.export"],
    ),
    event(
        "payment.returned",
        "The bank did not make a payment",
        &["payments.run.mark_returned"],
    ),
    event(
        "journal.posted",
        "A journal entry was posted",
        &["journal.post"],
    ),
    event(
        "party.created",
        "A customer or vendor was added",
        &["commercial.party.create"],
    ),
    event(
        "party.updated",
        "A customer or vendor was changed",
        &["commercial.party.update"],
    ),
    event(
        "bank_details.changed",
        "A vendor's bank details were changed",
        &[
            "commercial.bank_detail.store",
            "commercial.beneficiary.register",
            "commercial.beneficiary.revise",
        ],
    ),
    event(
        "approval.decided",
        "An approval was given or refused",
        &["workflow.approval.decide"],
    ),
    event(
        "period.closed",
        "A period was closed",
        &["close.period.commit"],
    ),
    event(
        "period.reopened",
        "A period was opened again",
        &["close.period.reopen"],
    ),
];

/// The event of a test the owner sends.
pub const TEST: &str = "webhook.test";

pub const OP_ADD: &str = "workspace.webhook.add";
pub const OP_CHANGE: &str = "workspace.webhook.change";
pub const OP_REMOVE: &str = "workspace.webhook.remove";
pub const OP_RESEND: &str = "workspace.webhook.resend";

/// Minutes to wait after each failure; after the last there is no other try.
const WAITS: [i64; 7] = [1, 5, 30, 120, 360, 720, 1440];
const MAX_ENDPOINTS: i64 = 20;
/// Sent at once, so a pass waits for one slow answer and not for twenty.
const BATCH: i64 = 20;
/// The most of a batch one address gets, so a slow or failing one leaves room
/// for the workspace's others.
const PER_ADDRESS: i64 = 5;
const LEASE_MINUTES: i64 = 2;
/// The longest one attempt takes, finding the address included.
pub const ATTEMPT: std::time::Duration = std::time::Duration::from_secs(10);
/// Workspaces sent for at the same time by one worker.
const WORKSPACES_AT_ONCE: usize = 8;
pub const KEEP_DAYS: i64 = 30;

/// How long to wait after the `failures`-th failure; `None`: give up.
pub fn wait_after(failures: i32) -> Option<Duration> {
    let n = usize::try_from(failures).ok()?.checked_sub(1)?;
    WAITS.get(n).copied().map(Duration::minutes)
}

fn event_of(operation: &str) -> &str {
    EVENTS
        .iter()
        .find(|e| e.operations.contains(&operation))
        .map_or(operation, |e| e.name)
}

/// The operations a list of event names stands for.
fn operations_of(events: &[String]) -> Result<Vec<String>, WorkspaceError> {
    if events.is_empty() {
        return Err(WorkspaceError::Invalid("choose at least one event"));
    }
    if events
        .iter()
        .any(|name| !EVENTS.iter().any(|e| e.name == name))
    {
        return Err(WorkspaceError::Invalid("unknown event"));
    }
    Ok(EVENTS
        .iter()
        .filter(|e| events.iter().any(|name| name == e.name))
        .flat_map(|e| e.operations.iter().map(|op| op.to_string()))
        .collect())
}

// ---------------------------------------------------------------------------
// signing
// ---------------------------------------------------------------------------

fn mac(secret: &str, at: i64, body: &str) -> Hmac<Sha256> {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("any key length");
    mac.update(at.to_string().as_bytes());
    mac.update(b".");
    mac.update(body.as_bytes());
    mac
}

/// `t=<unix>,v1=<hex>`: HMAC-SHA256 of `<unix>.<body>` under the secret.
pub fn signature(secret: &str, at: i64, body: &str) -> String {
    let bytes = mac(secret, at, body).finalize().into_bytes();
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!("t={at},v1={hex}")
}

fn secret_aad(id: Uuid) -> Vec<u8> {
    format!("ledgermind/webhook-secret/v1\0{id}").into_bytes()
}

// ---------------------------------------------------------------------------
// addresses
// ---------------------------------------------------------------------------

const ENDPOINT: &str = "id::text AS id, url, description, events, status, version, created_at, \
     (SELECT count(*)::bigint FROM webhook_deliveries d \
       WHERE d.endpoint_id = webhook_endpoints.id AND d.state = 'DEAD') AS undelivered";

fn endpoint(row: &QueryResult) -> Result<Value, sea_orm::DbErr> {
    Ok(json!({
        "id": row.try_get::<String>("", "id")?,
        "url": row.try_get::<String>("", "url")?,
        "description": row.try_get::<Option<String>>("", "description")?,
        "events": row.try_get::<Vec<String>>("", "events")?,
        "status": row.try_get::<String>("", "status")?.to_ascii_lowercase(),
        "version": row.try_get::<i32>("", "version")?,
        "undelivered": row.try_get::<i64>("", "undelivered")?,
        "created_at": format_utc_isoformat(row.try_get::<DateTime<Utc>>("", "created_at")?),
    }))
}

async fn read_endpoint(tx: &DatabaseTransaction, id: Uuid) -> Result<Value, WorkspaceError> {
    let row = tx
        .query_one(sql(
            &format!(
                "SELECT {ENDPOINT} FROM webhook_endpoints \
                 WHERE id = $1::uuid AND status <> 'REMOVED'"
            ),
            vec![id.to_string().into()],
        ))
        .await?
        .ok_or(WorkspaceError::NotFound)?;
    Ok(endpoint(&row)?)
}

/// The workspace's addresses, and the events there are.
pub async fn list(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
) -> Result<Value, WorkspaceError> {
    let items: Vec<Value> = in_workspace(registry, ctx, |tx| {
        Box::pin(async move {
            let rows = tx
                .query_all(sql(
                    &format!(
                        "SELECT {ENDPOINT} FROM webhook_endpoints \
                         WHERE status <> 'REMOVED' ORDER BY created_at, id"
                    ),
                    vec![],
                ))
                .await?;
            Ok(rows.iter().map(endpoint).collect::<Result<_, _>>()?)
        })
    })
    .await?;
    let events: Vec<Value> = EVENTS
        .iter()
        .map(|e| json!({ "name": e.name, "words": e.words }))
        .collect();
    Ok(json!({ "items": items, "events": events }))
}

/// An address the guard lets through, as it will be called. The network
/// addresses behind it are checked again at every delivery.
async fn checked_url(raw: &str) -> Result<String, WorkspaceError> {
    const NOT_PUBLIC: WorkspaceError = WorkspaceError::Invalid(
        "the address must be https on the standard port, on the public internet",
    );
    let url = parse_public_url(raw).map_err(|_| NOT_PUBLIC)?;
    net::resolve_target(&url).await.map_err(|_| NOT_PUBLIC)?;
    Ok(url.to_string())
}

/// What an owner sends to add an address.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddInput {
    pub url: String,
    #[serde(default)]
    pub description: Option<String>,
    pub events: Vec<String>,
}

/// Add an address. Its signing secret comes back once.
pub async fn add(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    owner: Uuid,
    input: AddInput,
) -> Result<(Value, String), WorkspaceError> {
    let operations = operations_of(&input.events)?;
    let description = clean_note(input.description.as_deref())?;
    let url = checked_url(&input.url).await?;
    let key = keys::data_key(registry, Place::Workspace(ctx.tenant_id()), true)
        .await
        .ok()
        .flatten()
        .ok_or(WorkspaceError::Refused {
            code: "SECRETS_KEY_UNAVAILABLE",
            message: "This server has no working secrets key, so a signing secret cannot be kept",
        })?;
    let id = Uuid::new_v4();
    let secret = format!("whsec_{}", keys::random_key());
    let sealed = key
        .seal(&secret_aad(id), &secret)
        .map_err(|_| WorkspaceError::Storage)?;
    let who = ctx.clone();
    let made = in_workspace(registry, ctx, move |tx| {
        Box::pin(async move {
            // One at a time, so the count holds.
            tx.execute_unprepared("LOCK TABLE webhook_endpoints IN SHARE ROW EXCLUSIVE MODE")
                .await?;
            let there: i64 = tx
                .query_one(sql(
                    "SELECT count(*)::bigint AS n FROM webhook_endpoints WHERE status <> 'REMOVED'",
                    vec![],
                ))
                .await?
                .map(|row| row.try_get("", "n"))
                .transpose()?
                .unwrap_or(0);
            if there >= MAX_ENDPOINTS {
                return Err(WorkspaceError::Conflict("a workspace can have 20 addresses"));
            }
            tx.execute(sql(
                "INSERT INTO webhook_endpoints \
                 (id, url, description, events, operations, secret_sealed, secret_nonce, created_by) \
                 VALUES ($1::uuid, $2, $3, $4, $5, $6, $7, $8::uuid)",
                vec![
                    id.to_string().into(),
                    url.into(),
                    description.into(),
                    input.events.into(),
                    operations.into(),
                    sealed.ciphertext.into(),
                    sealed.nonce.into(),
                    owner.to_string().into(),
                ],
            ))
            .await?;
            let made = read_endpoint(tx, id).await?;
            log(tx, &who, OP_ADD, made.clone()).await?;
            Ok(made)
        })
    })
    .await?;
    Ok((made, secret))
}

/// What an owner sends to change an address. A field left out stays.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChangeInput {
    pub expected_version: i32,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub events: Option<Vec<String>>,
    #[serde(default)]
    pub paused: Option<bool>,
}

pub async fn change(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    id: Uuid,
    input: ChangeInput,
) -> Result<Value, WorkspaceError> {
    let url = match &input.url {
        Some(raw) => Some(checked_url(raw).await?),
        None => None,
    };
    let operations = input.events.as_deref().map(operations_of).transpose()?;
    let description = clean_note(input.description.as_deref())?;
    let who = ctx.clone();
    in_workspace(registry, ctx, move |tx| {
        Box::pin(async move {
            let before = read_endpoint(tx, id).await?;
            let status = input.paused.map(|p| if p { "PAUSED" } else { "ACTIVE" });
            let done = tx
                .execute(sql(
                    "UPDATE webhook_endpoints \
                        SET url = COALESCE($3, url), \
                            description = CASE WHEN $4 THEN $5 ELSE description END, \
                            events = COALESCE($6::text[], events), \
                            operations = COALESCE($7::text[], operations), \
                            status = COALESCE($8, status), \
                            version = version + 1, updated_at = now() \
                      WHERE id = $1::uuid AND version = $2 AND status <> 'REMOVED'",
                    vec![
                        id.to_string().into(),
                        input.expected_version.into(),
                        url.into(),
                        input.description.is_some().into(),
                        description.into(),
                        input.events.into(),
                        operations.into(),
                        status.into(),
                    ],
                ))
                .await?;
            if done.rows_affected() == 0 {
                return Err(WorkspaceError::Conflict(
                    "the address changed; reload and retry",
                ));
            }
            let after = read_endpoint(tx, id).await?;
            log(tx, &who, OP_CHANGE, json!({ "from": before, "to": after })).await?;
            Ok(after)
        })
    })
    .await
}

/// Remove an address: its secret is erased and what waits for it is given up.
pub async fn remove(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    id: Uuid,
) -> Result<(), WorkspaceError> {
    let who = ctx.clone();
    in_workspace(registry, ctx, move |tx| {
        Box::pin(async move {
            let before = read_endpoint(tx, id).await?;
            tx.execute(sql(
                "UPDATE webhook_endpoints SET status = 'REMOVED', secret_sealed = NULL, \
                        secret_nonce = NULL, version = version + 1, updated_at = now() \
                 WHERE id = $1::uuid",
                vec![id.to_string().into()],
            ))
            .await?;
            tx.execute(sql(
                "UPDATE webhook_deliveries SET state = 'DEAD', finished_at = now(), \
                        lease_until = NULL \
                 WHERE endpoint_id = $1::uuid AND state = 'PENDING'",
                vec![id.to_string().into()],
            ))
            .await?;
            log(tx, &who, OP_REMOVE, before).await
        })
    })
    .await
}

/// Queue a test event for one address.
pub async fn test(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    id: Uuid,
) -> Result<Uuid, WorkspaceError> {
    let delivery = Uuid::new_v4();
    in_workspace(registry, ctx, move |tx| {
        Box::pin(async move {
            if read_endpoint(tx, id).await?["status"] != "active" {
                return Err(WorkspaceError::Conflict("resume the address first"));
            }
            tx.execute(sql(
                "INSERT INTO webhook_deliveries (id, endpoint_id, operation) \
                 VALUES ($1::uuid, $2::uuid, $3)",
                vec![
                    delivery.to_string().into(),
                    id.to_string().into(),
                    TEST.into(),
                ],
            ))
            .await?;
            Ok(delivery)
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// the delivery log
// ---------------------------------------------------------------------------

/// What a page of deliveries is narrowed to.
#[derive(Debug, Default)]
pub struct Narrow {
    pub endpoint: Option<Uuid>,
    /// `pending`, `delivered` or `dead`.
    pub state: Option<String>,
    pub limit: i64,
    pub after: Option<(DateTime<Utc>, Uuid)>,
}

const DELIVERY: &str = "d.id::text AS id, d.endpoint_id::text AS endpoint_id, e.url, \
     d.operation, d.state, d.attempts, d.next_attempt_at, d.created_at, d.finished_at, \
     a.at AS last_at, a.http_status AS last_status, a.error AS last_error \
     FROM webhook_deliveries d JOIN webhook_endpoints e ON e.id = d.endpoint_id \
     LEFT JOIN LATERAL (SELECT at, http_status, error FROM webhook_attempts \
                         WHERE delivery_id = d.id ORDER BY at DESC, id DESC LIMIT 1) a ON TRUE";

fn delivery(row: &QueryResult) -> Result<Value, sea_orm::DbErr> {
    let time = |column: &str| -> Result<Option<String>, sea_orm::DbErr> {
        Ok(row
            .try_get::<Option<DateTime<Utc>>>("", column)?
            .map(format_utc_isoformat))
    };
    let state: String = row.try_get("", "state")?;
    let operation: String = row.try_get("", "operation")?;
    Ok(json!({
        "id": row.try_get::<String>("", "id")?,
        "endpoint_id": row.try_get::<String>("", "endpoint_id")?,
        "url": row.try_get::<String>("", "url")?,
        "event": event_of(&operation),
        "state": state.to_ascii_lowercase(),
        "attempts": row.try_get::<i32>("", "attempts")?,
        "next_attempt_at": if state == "PENDING" { time("next_attempt_at")? } else { None },
        "created_at": time("created_at")?,
        "finished_at": time("finished_at")?,
        "last_attempt_at": time("last_at")?,
        "last_status": row.try_get::<Option<i32>>("", "last_status")?,
        "last_error": row.try_get::<Option<String>>("", "last_error")?,
    }))
}

/// Deliveries, newest first.
pub async fn deliveries(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    narrow: Narrow,
) -> Result<Value, WorkspaceError> {
    let state = match narrow.state.as_deref() {
        None => None,
        Some(s @ ("pending" | "delivered" | "dead")) => Some(s.to_ascii_uppercase()),
        Some(_) => {
            return Err(WorkspaceError::Invalid(
                "state must be pending, delivered or dead",
            ))
        }
    };
    in_workspace(registry, ctx, move |tx| {
        Box::pin(async move {
            let rows = tx
                .query_all(sql(
                    &format!(
                        "SELECT {DELIVERY} \
                         WHERE ($1::uuid IS NULL OR d.endpoint_id = $1::uuid) \
                           AND ($2::text IS NULL OR d.state = $2::text) \
                           AND ($3::timestamptz IS NULL \
                                OR (d.created_at, d.id) < ($3::timestamptz, $4::uuid)) \
                         ORDER BY d.created_at DESC, d.id DESC LIMIT {}",
                        narrow.limit + 1
                    ),
                    vec![
                        narrow.endpoint.map(|id| id.to_string()).into(),
                        state.into(),
                        narrow
                            .after
                            .map(|(at, _)| crate::admin::sql::ts_param(at))
                            .into(),
                        narrow.after.map(|(_, id)| id.to_string()).into(),
                    ],
                ))
                .await?;
            let mut keyed = Vec::with_capacity(rows.len());
            for row in &rows {
                keyed.push(page::Keyed {
                    at: row.try_get("", "created_at")?,
                    id: Uuid::parse_str(&row.try_get::<String>("", "id")?)
                        .map_err(|_| WorkspaceError::Storage)?,
                    json: delivery(row)?,
                });
            }
            let (items, next) = page::finish(keyed, narrow.limit);
            Ok(json!({ "items": items, "next_cursor": next }))
        })
    })
    .await
}

/// One delivery with every attempt.
pub async fn read_delivery(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    id: Uuid,
) -> Result<Value, WorkspaceError> {
    in_workspace(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = tx
                .query_one(sql(
                    &format!("SELECT {DELIVERY} WHERE d.id = $1::uuid"),
                    vec![id.to_string().into()],
                ))
                .await?
                .ok_or(WorkspaceError::NotFound)?;
            let mut view = delivery(&row)?;
            let attempts = tx
                .query_all(sql(
                    "SELECT at, http_status, error, took_ms FROM webhook_attempts \
                     WHERE delivery_id = $1::uuid ORDER BY at, id",
                    vec![id.to_string().into()],
                ))
                .await?;
            view["log"] = attempts
                .iter()
                .map(|a| {
                    Ok(json!({
                        "at": format_utc_isoformat(a.try_get::<DateTime<Utc>>("", "at")?),
                        "status": a.try_get::<Option<i32>>("", "http_status")?,
                        "error": a.try_get::<Option<String>>("", "error")?,
                        "took_ms": a.try_get::<i32>("", "took_ms")?,
                    }))
                })
                .collect::<Result<Vec<_>, sea_orm::DbErr>>()?
                .into();
            Ok(view)
        })
    })
    .await
}

/// Send a delivery that was given up again, from the first wait.
pub async fn resend(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    id: Uuid,
) -> Result<(), WorkspaceError> {
    let who = ctx.clone();
    in_workspace(registry, ctx, move |tx| {
        Box::pin(async move {
            let done = tx
                .execute(sql(
                    "UPDATE webhook_deliveries d SET state = 'PENDING', attempts = 0, \
                            next_attempt_at = now(), lease_until = NULL, finished_at = NULL \
                     FROM webhook_endpoints e \
                     WHERE d.id = $1::uuid AND d.state = 'DEAD' AND e.id = d.endpoint_id \
                       AND e.status <> 'REMOVED'",
                    vec![id.to_string().into()],
                ))
                .await?;
            if done.rows_affected() == 0 {
                return Err(WorkspaceError::Conflict(
                    "only an undelivered event of an address you still have can be sent again",
                ));
            }
            log(
                tx,
                &who,
                OP_RESEND,
                json!({ "delivery_id": id.to_string() }),
            )
            .await
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// the worker's side
// ---------------------------------------------------------------------------

/// What carries a request out. The worker uses [`PublicHttps`]; a test records.
pub trait Sender: Send + Sync {
    /// The status that came back, or why nothing did.
    fn send<'a>(
        &'a self,
        url: &'a str,
        headers: Vec<(&'static str, String)>,
        body: String,
    ) -> Pin<Box<dyn Future<Output = Result<u16, &'static str>> + Send + 'a>>;
}

pub struct PublicHttps;

fn in_words(error: net::NetError) -> &'static str {
    use net::NetError::*;
    match error {
        InvalidUrl(_) | Refused(_) => "the address is not on the public internet",
        Resolve => "the address could not be found",
        Timeout => "no answer within 10 seconds",
        Connect => "could not connect",
        Redirect | TooLarge | Transport => "the request failed",
    }
}

impl Sender for PublicHttps {
    fn send<'a>(
        &'a self,
        url: &'a str,
        headers: Vec<(&'static str, String)>,
        body: String,
    ) -> Pin<Box<dyn Future<Output = Result<u16, &'static str>> + Send + 'a>> {
        Box::pin(async move {
            // Judged again: what the name points to may have changed.
            let url =
                parse_public_url(url).map_err(|_| "the address is not on the public internet")?;
            let target = net::resolve_target(&url).await.map_err(in_words)?;
            net::post(&target, &headers, body).await.map_err(in_words)
        })
    }
}

struct Due {
    id: Uuid,
    endpoint_id: Uuid,
    url: String,
    sealed: (Vec<u8>, Vec<u8>),
    operation: String,
    occurred_at: DateTime<Utc>,
    resources: Value,
    failures: i32,
}

/// A waiting delivery `w` whose time has come and that nobody is sending.
const DUE: &str = "w.state = 'PENDING' AND w.next_attempt_at <= now() \
     AND (w.lease_until IS NULL OR w.lease_until < now())";

/// Whether [`deliver_due`] has anything to do: something to send, or a log
/// that is past its time.
pub async fn has_work(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
) -> Result<bool, WorkspaceError> {
    in_workspace(registry, ctx, |tx| {
        Box::pin(async move {
            // Partly migrated workspaces are served too.
            if !crate::finance::documents_out::table_exists(tx, "webhook_deliveries").await? {
                return Ok(false);
            }
            let row = tx
                .query_one(sql(
                    &format!(
                        "SELECT EXISTS (SELECT 1 FROM webhook_deliveries w \
                                         JOIN webhook_endpoints e \
                                           ON e.id = w.endpoint_id AND e.status = 'ACTIVE' \
                                        WHERE {DUE}) \
                             OR EXISTS (SELECT 1 FROM webhook_deliveries \
                                         WHERE state <> 'PENDING' \
                                           AND created_at < now() - interval '{KEEP_DAYS} days') \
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

/// Sends beside the worker's pass. A workspace has one batch out at a time and
/// at most [`WORKSPACES_AT_ONCE`] have one; the rest wait for a later pass,
/// which starts at another workspace each time.
pub struct Courier {
    registry: Arc<DbRegistry>,
    sender: Arc<dyn Sender>,
    places: Arc<tokio::sync::Semaphore>,
    out: Arc<Mutex<HashSet<Uuid>>>,
    tasks: Mutex<tokio::task::JoinSet<()>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A workspace whose batch is out, until the batch ends however it ends.
struct Out {
    all: Arc<Mutex<HashSet<Uuid>>>,
    tenant: Uuid,
    _place: tokio::sync::OwnedSemaphorePermit,
}

impl Drop for Out {
    fn drop(&mut self) {
        lock(&self.all).remove(&self.tenant);
    }
}

impl Courier {
    pub fn new(registry: Arc<DbRegistry>, sender: Arc<dyn Sender>) -> Self {
        Courier {
            registry,
            sender,
            places: Arc::new(tokio::sync::Semaphore::new(WORKSPACES_AT_ONCE)),
            out: Arc::default(),
            tasks: Mutex::default(),
        }
    }

    /// Start this workspace's batch and return at once. `false`: its last batch
    /// is still out, or every place is taken.
    pub fn dispatch(&self, ctx: &ResolvedExecutionContext) -> bool {
        let mut tasks = lock(&self.tasks);
        while tasks.try_join_next().is_some() {}
        let tenant = ctx.tenant_id();
        let Ok(place) = self.places.clone().try_acquire_owned() else {
            return false;
        };
        if !lock(&self.out).insert(tenant) {
            return false;
        }
        let out = Out {
            all: self.out.clone(),
            tenant,
            _place: place,
        };
        let (registry, sender, ctx) = (self.registry.clone(), self.sender.clone(), ctx.clone());
        tasks.spawn(async move {
            let _out = out;
            if let Err(error) = deliver_due(&registry, &ctx, &*sender).await {
                tracing::warn!(%error, %tenant, "webhooks could not be sent");
            }
        });
        true
    }

    /// Let what is out finish, for at most `grace`. What does not is sent again
    /// when its lease ends.
    pub async fn drain(&self, grace: std::time::Duration) {
        let mut tasks = std::mem::take(&mut *lock(&self.tasks));
        let finish = async { while tasks.join_next().await.is_some() {} };
        if tokio::time::timeout(grace, finish).await.is_err() {
            tracing::warn!("some webhooks were still being sent when the worker stopped");
        }
    }
}

async fn claim(tx: &DatabaseTransaction) -> Result<Vec<Due>, WorkspaceError> {
    let rows = tx
        .query_all(sql(
            &format!(
                "WITH due AS ( \
                   SELECT d.id FROM webhook_deliveries d \
                   WHERE d.id IN (SELECT q.id FROM ( \
                           SELECT w.id, w.next_attempt_at, row_number() OVER ( \
                                    PARTITION BY w.endpoint_id ORDER BY w.next_attempt_at) AS n \
                             FROM webhook_deliveries w \
                             JOIN webhook_endpoints e \
                               ON e.id = w.endpoint_id AND e.status = 'ACTIVE' \
                            WHERE {DUE}) q \
                          WHERE q.n <= {PER_ADDRESS} ORDER BY q.next_attempt_at LIMIT {BATCH}) \
                     AND d.state = 'PENDING' \
                     AND (d.lease_until IS NULL OR d.lease_until < now()) \
                   FOR UPDATE SKIP LOCKED), \
                 taken AS ( \
                   UPDATE webhook_deliveries d \
                      SET lease_until = now() + interval '{LEASE_MINUTES} minutes' \
                     FROM due WHERE d.id = due.id RETURNING d.*) \
                 SELECT t.id::text AS id, t.endpoint_id::text AS endpoint_id, e.url, \
                        e.secret_sealed, e.secret_nonce, t.operation, t.attempts, \
                        COALESCE(r.completed_at, t.created_at) AS occurred_at, \
                        COALESCE(r.business_ids, '[]'::jsonb)::text AS resources \
                   FROM taken t JOIN webhook_endpoints e ON e.id = t.endpoint_id \
                   LEFT JOIN command_receipts r ON r.command_id = t.command_id"
            ),
            vec![],
        ))
        .await?;
    let uuid = |raw: String| Uuid::parse_str(&raw).map_err(|_| WorkspaceError::Storage);
    rows.iter()
        .map(|row| {
            Ok(Due {
                id: uuid(row.try_get("", "id")?)?,
                endpoint_id: uuid(row.try_get("", "endpoint_id")?)?,
                url: row.try_get("", "url")?,
                sealed: (
                    row.try_get("", "secret_sealed")?,
                    row.try_get("", "secret_nonce")?,
                ),
                operation: row.try_get("", "operation")?,
                occurred_at: row.try_get("", "occurred_at")?,
                resources: serde_json::from_str(&row.try_get::<String>("", "resources")?)
                    .unwrap_or_else(|_| json!([])),
                failures: row.try_get("", "attempts")?,
            })
        })
        .collect()
}

fn body(ctx: &ResolvedExecutionContext, due: &Due) -> String {
    json!({
        "id": due.id.to_string(),
        "event": event_of(&due.operation),
        "occurred_at": format_utc_isoformat(due.occurred_at),
        "workspace_id": ctx.tenant_id().to_string(),
        "entity_id": ctx.entity_id().to_string(),
        "operation": due.operation,
        "resources": due.resources,
    })
    .to_string()
}

/// Send what is due, at most [`BATCH`] at once, and write every attempt down.
/// How many were sent and how many of those were received.
pub async fn deliver_due(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    sender: &dyn Sender,
) -> Result<(usize, usize), WorkspaceError> {
    let due = in_workspace(registry, ctx, |tx| {
        Box::pin(async move {
            tx.execute(sql(
                &format!(
                    "DELETE FROM webhook_deliveries WHERE state <> 'PENDING' \
                       AND created_at < now() - interval '{KEEP_DAYS} days'"
                ),
                vec![],
            ))
            .await?;
            claim(tx).await
        })
    })
    .await?;
    if due.is_empty() {
        return Ok((0, 0));
    }
    let key = keys::data_key(registry, Place::Workspace(ctx.tenant_id()), false)
        .await
        .ok()
        .flatten();
    let sends = due.iter().map(|due| {
        let key = key.clone();
        async move {
            let started = Instant::now();
            let secret = key.and_then(|key| {
                key.open(&secret_aad(due.endpoint_id), &due.sealed.0, &due.sealed.1)
                    .ok()
            });
            let answer = match secret {
                // Never sent unsigned.
                None => Err("the signing secret cannot be opened"),
                Some(secret) => {
                    let body = body(ctx, due);
                    let at = Utc::now().timestamp();
                    let headers = vec![
                        (
                            "ledgermind-signature",
                            signature(secret.expose(), at, &body),
                        ),
                        ("ledgermind-event", event_of(&due.operation).to_string()),
                        ("ledgermind-delivery", due.id.to_string()),
                    ];
                    tokio::time::timeout(ATTEMPT, sender.send(&due.url, headers, body))
                        .await
                        .unwrap_or(Err("no answer within 10 seconds"))
                }
            };
            let took = i32::try_from(started.elapsed().as_millis()).unwrap_or(i32::MAX);
            (due.id, due.failures, answer, took)
        }
    });
    let outcomes = futures::future::join_all(sends).await;
    let (sent, mut received) = (outcomes.len(), 0);
    let mut statements = Vec::with_capacity(sent * 2);
    for (id, failures, answer, took) in outcomes {
        let (status, error) = match answer {
            Ok(status) if (200..300).contains(&status) => (Some(i32::from(status)), None),
            Ok(status) => (
                Some(i32::from(status)),
                Some("the address did not accept it"),
            ),
            Err(why) => (None, Some(why)),
        };
        let wait = error.and_then(|_| wait_after(failures + 1));
        let state = match (error, wait) {
            (None, _) => {
                received += 1;
                "DELIVERED"
            }
            (Some(_), Some(_)) => "PENDING",
            (Some(_), None) => "DEAD",
        };
        statements.push(sql(
            "INSERT INTO webhook_attempts (id, delivery_id, http_status, error, took_ms) \
             SELECT $1::uuid, d.id, $3, $4, $5 FROM webhook_deliveries d WHERE d.id = $2::uuid",
            vec![
                Uuid::new_v4().to_string().into(),
                id.to_string().into(),
                status.into(),
                error.into(),
                took.into(),
            ],
        ));
        // Only what is still waiting: the address may have been removed while
        // the request was out.
        statements.push(sql(
            "UPDATE webhook_deliveries SET attempts = attempts + 1, state = $2, \
                    lease_until = NULL, \
                    next_attempt_at = now() + make_interval(mins => $3::int), \
                    finished_at = CASE WHEN $2 = 'PENDING' THEN NULL ELSE now() END \
             WHERE id = $1::uuid AND state = 'PENDING'",
            vec![
                id.to_string().into(),
                state.into(),
                wait.map_or(0, |w| i32::try_from(w.num_minutes()).unwrap_or(i32::MAX))
                    .into(),
            ],
        ));
    }
    in_workspace(registry, ctx, move |tx| {
        Box::pin(async move {
            for statement in statements {
                tx.execute(statement).await?;
            }
            Ok(())
        })
    })
    .await?;
    Ok((sent, received))
}
