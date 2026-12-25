//! `/api/v2/ai-activity`: a workspace's own log of its AI calls.
//!
//! The workspace's owner and external auditors see every record; anybody else
//! sees their own. Reading another person's record and exporting are written
//! to the workspace's event log in the same transaction, before any text is
//! given out. Relayed calls belong to no workspace and are not here.

use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use sea_orm::{ConnectionTrait, Value as SqlValue};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;
use uuid::Uuid;

use super::store::{self, Actor, Filter, Place, RecordError};
use super::{choice, keys, moderation, retention_days, MAX_RETENTION_DAYS};
use crate::admin::error::AdminError;
use crate::admin::{page, sql, validate};
use crate::db::DbRegistry;
use crate::errors::AuthError;
use crate::AppState;

/// The most records one export answers; ask again with the cursor for more.
const EXPORT_PAGE: i64 = 500;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v2/ai-activity", get(list))
        .route("/api/v2/ai-activity/export", get(export))
        .route("/api/v2/ai-activity/events", get(events))
        .route(
            "/api/v2/ai-activity/retention",
            get(get_retention).put(put_retention),
        )
        .route("/api/v2/ai-activity/{id}", get(read))
        .route("/api/v2/ai-activity/{id}/report", post(report))
}

/// What the caller may do with the workspace's records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Access {
    /// See everybody's records, export them, and see the event log.
    pub everyone: bool,
    /// Set how long records are kept.
    pub owner: bool,
}

/// Access by the person's role in the workspace.
pub fn access(role: &str) -> Access {
    Access {
        everyone: matches!(role, "COMPANY_OWNER" | "EXTERNAL_AUDITOR"),
        owner: role == "COMPANY_OWNER",
    }
}

/// The signed-in person, the workspace they named, and what they may do.
struct Me {
    registry: Arc<DbRegistry>,
    person: Uuid,
    tenant: Uuid,
    access: Access,
}

impl Me {
    fn place(&self) -> Place {
        Place::Workspace(self.tenant)
    }
}

fn auth_error(error: AuthError) -> AdminError {
    match error {
        AuthError::Unauthorized(detail) => AdminError::Unauthenticated(detail),
        AuthError::Forbidden(detail) => AdminError::Forbidden(detail),
        AuthError::ServerMisconfiguration(detail) => AdminError::Internal(detail.to_string()),
    }
}

impl From<RecordError> for AdminError {
    fn from(error: RecordError) -> Self {
        // The detail is logged by the error type; it never holds text.
        AdminError::Internal(error.to_string())
    }
}

async fn me(state: &AppState, headers: &HeaderMap) -> Result<Me, AdminError> {
    let ctx = crate::api::tenant_context(state, headers)
        .await
        .map_err(auth_error)?;
    let registry = crate::admin::registry(state)?.clone();
    let person = Uuid::parse_str(&ctx.user_id)
        .map_err(|_| AdminError::Forbidden("this account cannot read AI activity"))?;
    let tenant = Uuid::parse_str(&ctx.tenant_id)
        .map_err(|_| AdminError::Forbidden("this workspace has no AI activity"))?;
    let access = if state.local.is_some() {
        // The books on this computer have one person: their owner.
        access("COMPANY_OWNER")
    } else {
        let role = registry
            .catalog
            .query_one(sql::stmt(
                "SELECT assigned_role::text AS role FROM global_catalog.tenant_assignments \
                 WHERE user_id = $1::uuid AND tenant_id = $2::uuid",
                vec![
                    SqlValue::from(person.to_string()),
                    SqlValue::from(tenant.to_string()),
                ],
            ))
            .await?
            .map(|row| sql::get::<String>(&row, "role"))
            .transpose()?
            .unwrap_or_default();
        access(&role)
    };
    Ok(Me {
        registry,
        person,
        tenant,
        access,
    })
}

fn instant(field: &str, raw: Option<&str>) -> Result<Option<DateTime<Utc>>, AdminError> {
    raw.map(str::trim)
        .filter(|raw| !raw.is_empty())
        .map(|raw| {
            DateTime::parse_from_rfc3339(raw)
                .map(|at| at.with_timezone(&Utc))
                .map_err(|_| AdminError::invalid(format!("{field} must be an RFC 3339 time")))
        })
        .transpose()
}

#[derive(Debug, Default, Deserialize)]
struct Narrow {
    from: Option<String>,
    to: Option<String>,
    user_id: Option<String>,
    purpose: Option<String>,
    limit: Option<String>,
    cursor: Option<String>,
}

impl Narrow {
    /// The filter this person may use: their own records unless they may see
    /// everybody's.
    fn filter(&self, me: &Me) -> Result<Filter, AdminError> {
        let asked = self
            .user_id
            .as_deref()
            .map(|raw| sql::parse_uuid(raw, "user_id"))
            .transpose()?;
        let user_id = match (me.access.everyone, asked) {
            (true, asked) => asked,
            (false, None) => Some(me.person),
            (false, Some(asked)) if asked == me.person => Some(asked),
            (false, Some(_)) => {
                return Err(AdminError::Forbidden(
                    "only the owner and external auditors see other people's AI activity",
                ))
            }
        };
        Ok(Filter {
            user_id,
            purpose: self.purpose.clone().filter(|p| !p.trim().is_empty()),
            from: instant("from", self.from.as_deref())?,
            to: instant("to", self.to.as_deref())?,
        })
    }
}

/// `GET /api/v2/ai-activity`: records without their text, newest first.
async fn list(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(narrow): Query<Narrow>,
) -> Result<Json<Value>, AdminError> {
    let me = me(&state, &headers).await?;
    let filter = narrow.filter(&me)?;
    let page = page::parse_page(narrow.limit.as_deref(), narrow.cursor.as_deref())?;
    let place = me.place();
    let (limit, after) = (page.limit, page.after);
    let entries = store::at(&me.registry, place, move |tx| {
        Box::pin(async move { store::list(tx, place, &filter, limit + 1, after.as_ref()).await })
    })
    .await?;
    let keyed = entries
        .iter()
        .map(|entry| page::Keyed {
            at: entry.at,
            id: entry.id,
            json: entry.json(),
        })
        .collect();
    let (items, next) = page::finish(keyed, limit);
    let mut answer = page::envelope(items, next);
    answer["everyone"] = json!(me.access.everyone);
    Ok(Json(answer))
}

/// The key that opens the workspace's records, which must exist by now.
async fn key(me: &Me) -> Result<super::DataKey, AdminError> {
    keys::data_key(&me.registry, me.place(), false)
        .await
        .map_err(|error| AdminError::Internal(error.to_string()))?
        .ok_or_else(|| AdminError::Internal("the workspace has no record key".to_string()))
}

/// `GET /api/v2/ai-activity/{id}`: one record with its text.
async fn read(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, AdminError> {
    let me = me(&state, &headers).await?;
    let id = sql::parse_uuid(&id, "record id")?;
    let (place, person, everyone) = (me.place(), me.person, me.access.everyone);
    let found = store::at(&me.registry, place, move |tx| {
        Box::pin(async move {
            let Some(record) = store::get_sealed(tx, place, id).await? else {
                return Ok(None);
            };
            let own = record.entry.user_id == Some(person);
            if !own && !everyone {
                return Ok(None);
            }
            if !own {
                store::event(tx, Actor::Person(person), "VIEWED", Some(id), json!({})).await?;
            }
            Ok(Some(record))
        })
    })
    .await?
    // Somebody else's record reads as none at all.
    .ok_or_else(|| AdminError::not_found("record not found"))?;
    let opened = store::unseal(&key(&me).await?, place, found)?;
    Ok(Json(opened.json()))
}

/// `GET /api/v2/ai-activity/export?from=&to=&user_id=&cursor=`: records with
/// their text, one JSON object a line, newest first. `x-next-cursor` names the
/// next part, when there is one.
async fn export(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(narrow): Query<Narrow>,
) -> Result<Response, AdminError> {
    let me = me(&state, &headers).await?;
    let filter = narrow.filter(&me)?;
    let page = page::parse_page(None, narrow.cursor.as_deref())?;
    let (place, person, after) = (me.place(), me.person, page.after);
    let detail = json!({
        "from": narrow.from,
        "to": narrow.to,
        "user_id": filter.user_id.map(|id| id.to_string()),
    });
    let mut sealed = store::at(&me.registry, place, move |tx| {
        Box::pin(async move {
            let records =
                store::list_sealed(tx, place, &filter, EXPORT_PAGE + 1, after.as_ref()).await?;
            let mut detail = detail;
            detail["records"] = json!(records.len().min(EXPORT_PAGE as usize));
            store::event(tx, Actor::Person(person), "EXPORTED", None, detail).await?;
            Ok(records)
        })
    })
    .await?;
    let more = sealed.len() > EXPORT_PAGE as usize;
    sealed.truncate(EXPORT_PAGE as usize);
    let next = sealed
        .last()
        .filter(|_| more)
        .map(|last| page::encode_cursor(last.entry.at, &last.entry.id));
    let mut lines = String::new();
    if !sealed.is_empty() {
        let key = key(&me).await?;
        for record in sealed {
            lines.push_str(&store::unseal(&key, place, record)?.json().to_string());
            lines.push('\n');
        }
    }
    let mut response = (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "application/x-ndjson"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"ai-activity.ndjson\"",
            ),
            (header::CACHE_CONTROL, "no-store"),
        ],
        lines,
    )
        .into_response();
    if let Some(cursor) = next.and_then(|cursor| cursor.parse().ok()) {
        response.headers_mut().insert("x-next-cursor", cursor);
    }
    Ok(response)
}

fn owner_or_auditor(me: &Me) -> Result<(), AdminError> {
    if me.access.everyone {
        Ok(())
    } else {
        Err(AdminError::Forbidden(
            "only the owner and external auditors can see this",
        ))
    }
}

/// `GET /api/v2/ai-activity/events`: who read, exported, reported and purged.
async fn events(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(narrow): Query<Narrow>,
) -> Result<Json<Value>, AdminError> {
    let me = me(&state, &headers).await?;
    owner_or_auditor(&me)?;
    let page = page::parse_page(narrow.limit.as_deref(), narrow.cursor.as_deref())?;
    let mut builder = sql::SqlBuilder::new(
        "SELECT e.id::text AS id, e.created_at, e.actor_kind, e.actor_id::text AS actor_id, \
         e.action, e.record_id::text AS record_id, e.detail::text AS detail \
         FROM ai_record_events e",
    );
    builder.after("e.created_at", "e.id", page.after.as_ref());
    let statement = builder.finish(&format!(
        "ORDER BY e.created_at DESC, e.id DESC LIMIT {}",
        page.limit + 1
    ));
    let rows = store::at(&me.registry, me.place(), move |tx| {
        Box::pin(async move { Ok(tx.query_all(statement).await?) })
    })
    .await?;
    let mut keyed = Vec::with_capacity(rows.len());
    for row in &rows {
        let at: DateTime<Utc> = sql::get(row, "created_at")?;
        let id = sql::uuid_col(row, "id")?;
        let detail: String = sql::get(row, "detail")?;
        keyed.push(page::Keyed {
            at,
            id,
            json: json!({
                "id": id.to_string(),
                "at": crate::render::format_utc_isoformat(at),
                "actor_kind": sql::get::<String>(row, "actor_kind")?.to_ascii_lowercase(),
                "actor_id": sql::get::<Option<String>>(row, "actor_id")?,
                "action": sql::get::<String>(row, "action")?.to_ascii_lowercase(),
                "record_id": sql::get::<Option<String>>(row, "record_id")?,
                "detail": serde_json::from_str::<Value>(&detail).unwrap_or(Value::Null),
            }),
        });
    }
    let (items, next) = page::finish(keyed, page.limit);
    Ok(Json(page::envelope(items, next)))
}

async fn retention_view(me: &Me) -> Result<Json<Value>, AdminError> {
    let own: Option<i32> = store::at(&me.registry, me.place(), |tx| {
        Box::pin(async move {
            let row = tx
                .query_one(sql::stmt(
                    "SELECT retention_days FROM ai_record_policy WHERE single",
                    vec![],
                ))
                .await?;
            Ok(match row {
                Some(row) => row.try_get::<Option<i32>>("", "retention_days")?,
                None => None,
            })
        })
    })
    .await?;
    let platform = choice(&me.registry).await;
    Ok(Json(json!({
        "days": retention_days(&platform, own.map(i64::from)),
        "own_days": own,
        "platform_days": platform.retention_days,
        "min_days": platform.min_retention_days,
    })))
}

/// `GET /api/v2/ai-activity/retention`
async fn get_retention(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, AdminError> {
    let me = me(&state, &headers).await?;
    retention_view(&me).await
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RetentionBody {
    /// `null` follows the platform's period.
    days: Option<i64>,
}

/// `PUT /api/v2/ai-activity/retention`: the owner sets the workspace's period.
async fn put_retention(
    State(state): State<AppState>,
    headers: HeaderMap,
    crate::admin::AdminJson(body): crate::admin::AdminJson<RetentionBody>,
) -> Result<Json<Value>, AdminError> {
    let me = me(&state, &headers).await?;
    if !me.access.owner {
        return Err(AdminError::Forbidden(
            "only the owner can change how long AI activity is kept",
        ));
    }
    let platform = choice(&me.registry).await;
    if let Some(days) = body.days {
        if !(platform.min_retention_days..=MAX_RETENTION_DAYS).contains(&days) {
            return Err(AdminError::invalid(format!(
                "days must be from {} to {MAX_RETENTION_DAYS}, or null",
                platform.min_retention_days
            )));
        }
    }
    let days = body.days.and_then(|days| i32::try_from(days).ok());
    let person = me.person;
    store::at(&me.registry, me.place(), move |tx| {
        Box::pin(async move {
            tx.execute(sql::stmt(
                "INSERT INTO ai_record_policy (single, retention_days, updated_by) \
                 VALUES (TRUE, $1, $2::uuid) \
                 ON CONFLICT (single) DO UPDATE SET retention_days = EXCLUDED.retention_days, \
                   updated_by = EXCLUDED.updated_by, updated_at = now()",
                vec![SqlValue::from(days), SqlValue::from(person.to_string())],
            ))
            .await?;
            store::event(
                tx,
                Actor::Person(person),
                "RETENTION_CHANGED",
                None,
                json!({ "days": days }),
            )
            .await
        })
    })
    .await?;
    retention_view(&me).await
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReportBody {
    reason: String,
}

/// `POST /api/v2/ai-activity/{id}/report`: tell the platform's operators about
/// an answer. They see that it was reported and why; reading the text is a step
/// of its own, which this workspace's event log then shows.
async fn report(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    crate::admin::AdminJson(body): crate::admin::AdminJson<ReportBody>,
) -> Result<(StatusCode, Json<Value>), AdminError> {
    let me = me(&state, &headers).await?;
    if state.local.is_some() {
        return Err(AdminError::not_found(
            "books on this computer have no operator to report to",
        ));
    }
    let id = sql::parse_uuid(&id, "record id")?;
    let reason = validate::require_reason(&body.reason)?;
    let (place, person, everyone) = (me.place(), me.person, me.access.everyone);
    let author = store::at(&me.registry, place, move |tx| {
        Box::pin(async move {
            let Some(record) = store::get_sealed(tx, place, id).await? else {
                return Ok(None);
            };
            if record.entry.user_id != Some(person) && !everyone {
                return Ok(None);
            }
            store::event(tx, Actor::Person(person), "REPORTED", Some(id), json!({})).await?;
            Ok(Some(record.entry.user_id))
        })
    })
    .await?
    .ok_or_else(|| AdminError::not_found("record not found"))?;
    let item = moderation::queue(
        &me.registry,
        &moderation::Subject {
            surface: moderation::ANSWER,
            tenant_id: Some(me.tenant),
            user_id: author,
            record_id: Some(id),
        },
        "report",
        &[],
        Some(&reason),
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "report_id": item.to_string() })),
    ))
}
