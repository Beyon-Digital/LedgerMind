//! `/api/v2/finance/imports`: bring a client's books in from another product.
//! For people who may post journals; an API key is refused (`wire::resolve`).
//! Files are uploaded as media first and named here by id. Posting and undoing
//! are asked for here and done by the worker; `state` says how it went.

use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::NaiveDate;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::plan::Plan;
use super::table::{fields, Settings};
use super::{post as posting, store, Role, Side, Source};
use crate::api::v2::wire::{self, ApiErr};
use crate::db::DbRegistry;
use crate::finance::authorization::{capability, ResolvedExecutionContext};
use crate::workspaces::WorkspaceError;
use crate::AppState;

pub fn router() -> Router<AppState> {
    let at = |path: &str| format!("/api/v2/finance/imports{path}");
    Router::new()
        .route(&at(""), get(list).post(create))
        .route(&at("/formats"), get(formats))
        .route(&at("/{id}"), get(read))
        .route(&at("/{id}/files"), post(add_file))
        .route(&at("/{id}/files/{file}"), post(set_file))
        .route(&at("/{id}/files/{file}/remove"), post(remove_file))
        .route(&at("/{id}/review"), get(review))
        .route(&at("/{id}/review/{list}"), get(review_list))
        .route(&at("/{id}/choices"), post(choose))
        .route(&at("/{id}/post"), post(ask_post))
        .route(&at("/{id}/reverse"), post(ask_reverse))
        .route(&at("/{id}/discard"), post(discard))
}

type Answer = Result<Response, ApiErr>;
type Acting = (Arc<DbRegistry>, ResolvedExecutionContext);

fn refusal(error: WorkspaceError) -> ApiErr {
    match error {
        WorkspaceError::Invalid(reason) => ApiErr::invalid(reason),
        WorkspaceError::Conflict(reason) => {
            ApiErr::new("VERSION_CONFLICT", reason, "reload and retry")
        }
        WorkspaceError::Forbidden => ApiErr::new("FORBIDDEN", "not_allowed", "ask an owner"),
        WorkspaceError::Refused { message, .. } => {
            ApiErr::new("FORBIDDEN", message, "ask an owner")
        }
        WorkspaceError::NotFound => ApiErr::new(
            "RESOURCE_NOT_FOUND",
            "not_found",
            "check the identifier and retry",
        ),
        WorkspaceError::Storage => ApiErr::dependency("import_storage"),
    }
}

fn ok(data: Value) -> Answer {
    Ok(wire::ok_json(json!({ "ok": true, "data": data })))
}

fn body<T: DeserializeOwned>(bytes: &Bytes) -> Result<T, ApiErr> {
    if bytes.len() > wire::MAX_BODY_BYTES {
        return Err(ApiErr::invalid("body_too_large"));
    }
    serde_json::from_slice(bytes).map_err(|_| ApiErr::invalid("the body has the wrong fields"))
}

async fn acting(state: &AppState, headers: &HeaderMap) -> Result<Acting, ApiErr> {
    let (registry, ctx) = wire::resolve(state, headers).await?;
    if ctx.has_capability(capability::JOURNAL_POST) {
        return Ok((registry, ctx));
    }
    Err(ApiErr::new(
        "FORBIDDEN",
        format!("capability:{}", capability::JOURNAL_POST),
        "ask an owner for access to post journals",
    ))
}

/// The files each source gives, how to get them, and whether its maker
/// documents their layout (spec design.md, "What the vendors document").
async fn formats(State(state): State<AppState>, headers: HeaderMap) -> Answer {
    acting(&state, &headers).await?;
    let table = |role: Role, how: &str| {
        json!({
            "role": role.as_str().to_ascii_lowercase(), "how": how, "documented": false,
            "fields": fields(role),
        })
    };
    let tables = |accounts: &str, balance: &str, contacts: &str, open: &str| {
        json!([
            table(Role::Accounts, accounts),
            table(Role::TrialBalance, balance),
            table(Role::Customers, contacts),
            table(Role::Vendors, contacts),
            table(Role::OpenInvoices, open),
            table(Role::OpenBills, open),
        ])
    };
    ok(json!({ "sources": [
        {
            "source": "tally",
            "files": [{
                "role": "masters",
                "how": "Export > Masters, format XML, with \"Export closing balance as opening balance\" on and the period ending on the opening date.",
                "documented": true,
                "undocumented": "Which sign is a debit, and the open bills inside a ledger. Check the totals and a few contacts.",
                "fields": [],
            }],
        },
        {
            "source": "zoho",
            "files": tables(
                "Accountant > Chart of Accounts > Export.",
                "The Trial Balance report as at the opening date, exported.",
                "Sales > Customers, or Purchases > Vendors > Export.",
                "Export the invoices or bills that are not paid, with their balance.",
            ),
        },
        {
            "source": "quickbooks",
            "files": tables(
                "The Account List report, exported to Excel.",
                "The Trial Balance report as at the opening date, exported to Excel.",
                "Settings > Export data > Lists.",
                "The Open Invoices or Unpaid Bills report as at the opening date, exported to Excel.",
            ),
        },
        {
            "source": "other",
            "files": tables(
                "A list with each account's name and type.",
                "A list with each account and its debit or credit.",
                "A list with each name.",
                "A list with the contact, number, date and amount still open.",
            ),
        },
    ]}))
}

async fn list(State(state): State<AppState>, headers: HeaderMap) -> Answer {
    let (registry, ctx) = acting(&state, &headers).await?;
    let items = store::list(&registry, &ctx).await.map_err(refusal)?;
    ok(json!({ "items": items }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Create {
    source: String,
    as_of_date: NaiveDate,
}

async fn create(State(state): State<AppState>, headers: HeaderMap, bytes: Bytes) -> Answer {
    let (registry, ctx) = acting(&state, &headers).await?;
    let input: Create = body(&bytes)?;
    let source = Source::parse(&input.source).ok_or_else(|| {
        ApiErr::invalid_field("source", "expected tally, zoho, quickbooks or other")
    })?;
    if state.media_backend.is_none() {
        return Err(ApiErr::new(
            "FEATURE_UNAVAILABLE",
            "file_storage_not_configured",
            "ask the server's administrator to set up file storage",
        ));
    }
    let made = store::create(&registry, &ctx, source, input.as_of_date)
        .await
        .map_err(refusal)?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "ok": true, "data": made })),
    )
        .into_response())
}

async fn read(State(state): State<AppState>, headers: HeaderMap, Path(id): Path<Uuid>) -> Answer {
    let (registry, ctx) = acting(&state, &headers).await?;
    ok(store::read(&registry, &ctx, id).await.map_err(refusal)?)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AddFile {
    media_id: Uuid,
    role: String,
}

async fn add_file(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    bytes: Bytes,
) -> Answer {
    let (registry, ctx) = acting(&state, &headers).await?;
    let input: AddFile = body(&bytes)?;
    let role = Role::parse(&input.role)
        .ok_or_else(|| ApiErr::invalid_field("role", "unknown kind of file"))?;
    ok(store::add_file(&registry, &ctx, id, input.media_id, role)
        .await
        .map_err(refusal)?)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SetFile {
    #[serde(default)]
    settings: Settings,
    confirmed: bool,
}

async fn set_file(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((id, file)): Path<(Uuid, Uuid)>,
    bytes: Bytes,
) -> Answer {
    let (registry, ctx) = acting(&state, &headers).await?;
    let input: SetFile = body(&bytes)?;
    ok(
        store::set_file(&registry, &ctx, id, file, input.settings, input.confirmed)
            .await
            .map_err(refusal)?,
    )
}

async fn remove_file(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((id, file)): Path<(Uuid, Uuid)>,
) -> Answer {
    let (registry, ctx) = acting(&state, &headers).await?;
    ok(store::remove_file(&registry, &ctx, id, file)
        .await
        .map_err(refusal)?)
}

async fn review(State(state): State<AppState>, headers: HeaderMap, Path(id): Path<Uuid>) -> Answer {
    let (registry, ctx) = acting(&state, &headers).await?;
    let plan = store::review(&registry, &ctx, id).await.map_err(refusal)?;
    ok(plan.summary())
}

#[derive(Deserialize)]
struct Part {
    #[serde(default)]
    offset: usize,
    limit: Option<usize>,
    /// Only rows that would create something.
    #[serde(default)]
    new: bool,
}

async fn review_list(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((id, list)): Path<(Uuid, String)>,
    Query(part): Query<Part>,
) -> Answer {
    let (registry, ctx) = acting(&state, &headers).await?;
    let plan = store::review(&registry, &ctx, id).await.map_err(refusal)?;
    let names: HashMap<Uuid, &str> = plan
        .parties
        .iter()
        .map(|p| (p.party_id, p.name.as_str()))
        .collect();
    let items: Vec<Value> = match list.as_str() {
        "accounts" => plan
            .accounts
            .iter()
            .filter(|a| !part.new || a.creates)
            .map(Plan::account_json)
            .collect(),
        "contacts" => plan
            .parties
            .iter()
            .filter(|p| !part.new || p.creates)
            .map(Plan::party_json)
            .collect(),
        "invoices" => plan
            .batch
            .receivables
            .iter()
            .map(|item| plan.item_json(Side::Receivable, item, &names))
            .collect(),
        "bills" => plan
            .batch
            .payables
            .iter()
            .map(|item| plan.item_json(Side::Payable, item, &names))
            .collect(),
        _ => {
            return Err(ApiErr::new(
                "RESOURCE_NOT_FOUND",
                "not_found",
                "ask for accounts, contacts, invoices or bills",
            ))
        }
    };
    let total = items.len();
    let items: Vec<Value> = items
        .into_iter()
        .skip(part.offset)
        .take(part.limit.unwrap_or(100).clamp(1, 500))
        .collect();
    ok(json!({ "items": items, "total": total, "offset": part.offset }))
}

async fn choose(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    bytes: Bytes,
) -> Answer {
    let (registry, ctx) = acting(&state, &headers).await?;
    store::choose(&registry, &ctx, id, body(&bytes)?)
        .await
        .map_err(refusal)?;
    let plan = store::review(&registry, &ctx, id).await.map_err(refusal)?;
    ok(plan.summary())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Approve {
    digest: String,
}

async fn ask_post(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    bytes: Bytes,
) -> Answer {
    let (registry, ctx) = acting(&state, &headers).await?;
    let input: Approve = body(&bytes)?;
    // Said now rather than after the worker has tried.
    let plan = store::review(&registry, &ctx, id).await.map_err(refusal)?;
    posting::require_access(&ctx, &plan).map_err(ApiErr::from)?;
    ok(store::ask_post(&registry, &ctx, id, input.digest)
        .await
        .map_err(refusal)?)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Undo {
    reason: String,
}

async fn ask_reverse(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    bytes: Bytes,
) -> Answer {
    let (registry, ctx) = acting(&state, &headers).await?;
    let input: Undo = body(&bytes)?;
    ok(store::ask_reverse(&registry, &ctx, id, input.reason)
        .await
        .map_err(refusal)?)
}

async fn discard(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Answer {
    let (registry, ctx) = acting(&state, &headers).await?;
    store::discard(&registry, &ctx, id).await.map_err(refusal)?;
    ok(json!({ "discarded": id }))
}
