//! The AI model catalogue (`global_catalog.ai_models`): the models each
//! provider offers, as the vendor names them.
//!
//! Discovery writes into it ([`refresh`]): new models arrive unpublished, the
//! ones the vendor still lists are marked seen, and the ones it no longer lists
//! are marked retired. Nothing here deletes a model or a price row.
//!
//! The models a provider PUBLISHES stay exactly its `model_ids`, in order: a
//! database trigger keeps `ai_models.published` equal to membership of that
//! array (migration `m20261226_000017_ai_models`). Publishing and hiding
//! therefore write `model_ids` and bump the provider's `updated_at`, and every
//! process adopts the change through `admin::lm_sync`, the same way it adopts
//! any other provider edit.

use std::collections::{BTreeMap, BTreeSet};

use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use chrono::{DateTime, Utc};
use sea_orm::{ConnectionTrait, TransactionTrait, Value};
use serde::{Deserialize, Deserializer};
use serde_json::{json, Value as JsonValue};
use uuid::Uuid;

use super::{
    audit,
    auth::AdminPrincipal,
    discovery,
    error::AdminError,
    model_prices::{self, PriceRow},
    providers::{self, ProviderRow},
    reason::{self, noted, OptionalReason},
    registry, sql, validate, AdminJson, AdminQuery,
};
use crate::api::v2::wire::{json_body, BodyFault, MAX_BODY_BYTES};
use crate::{copilot::lm, db::DbRegistry, AppState};

/// The longest model id the catalogue, a run and the ledger hold.
pub const MAX_MODEL_ID_CHARS: usize = 127;

pub const CODE_RETIRED: &str = "MODEL_RETIRED";
pub const CODE_LAST_PUBLISHED: &str = "LAST_PUBLISHED_MODEL";

pub const SOURCE_DISCOVERY: &str = "discovery";
pub const SOURCE_MANUAL: &str = "manual";

pub const HELD_DEFAULT: &str = "default_model";
pub const HELD_LAST_PUBLISHED: &str = "last_published_model";

// ---------------------------------------------------------------------------
// Refresh plan (pure)
// ---------------------------------------------------------------------------

/// What the catalogue already knows about one model of the provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Known {
    pub model_id: String,
    /// Came from discovery (only such a model is retired by a refresh).
    pub from_discovery: bool,
    pub published: bool,
    pub retired: bool,
    /// The provider's default model.
    pub is_default: bool,
}

/// A model a refresh leaves alone although the vendor no longer lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub model_id: String,
    pub reason: &'static str,
}

/// What a refresh does to the catalogue. It names no deletion and no price.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RefreshPlan {
    /// New models, added unpublished.
    pub add: Vec<discovery::Model>,
    /// Models the catalogue has and the vendor lists: marked seen.
    pub seen: Vec<discovery::Model>,
    /// Retired models the vendor lists again: un-retired, left unpublished.
    pub restore: Vec<String>,
    /// Models to retire (and stop publishing).
    pub retire: Vec<String>,
    pub held: Vec<Held>,
    /// Why nothing was retired: `truncated` or `empty`.
    pub retire_skipped: Option<&'static str>,
    /// Listed ids the catalogue cannot hold (too long).
    pub skipped: usize,
}

/// Plan a refresh from the catalogue's rows and the vendor's list.
///
/// `truncated` says the list was cut short. `needs_model` says the provider
/// cannot work with no published model (every kind but `mock`).
pub fn plan_refresh(
    existing: &[Known],
    listed: &[discovery::Model],
    truncated: bool,
    needs_model: bool,
) -> RefreshPlan {
    let mut plan = RefreshPlan::default();
    let known: BTreeMap<&str, &Known> = existing
        .iter()
        .map(|model| (model.model_id.as_str(), model))
        .collect();
    let mut listed_ids: BTreeSet<&str> = BTreeSet::new();
    for model in listed {
        if model.id.is_empty() || model.id.chars().count() > MAX_MODEL_ID_CHARS {
            plan.skipped += 1;
            continue;
        }
        if !listed_ids.insert(model.id.as_str()) {
            continue;
        }
        match known.get(model.id.as_str()) {
            None => plan.add.push(model.clone()),
            Some(found) => {
                plan.seen.push(model.clone());
                if found.retired {
                    plan.restore.push(found.model_id.clone());
                }
            }
        }
    }

    // A list that was cut short or came back empty says nothing about what the
    // vendor stopped offering.
    if truncated {
        plan.retire_skipped = Some("truncated");
        return plan;
    }
    if listed_ids.is_empty() {
        plan.retire_skipped = Some("empty");
        return plan;
    }
    let mut published_left = existing.iter().filter(|model| model.published).count();
    let mut candidates: Vec<&Known> = existing
        .iter()
        .filter(|model| {
            model.from_discovery && !model.retired && !listed_ids.contains(model.model_id.as_str())
        })
        .collect();
    candidates.sort_by(|a, b| a.model_id.cmp(&b.model_id));
    for model in candidates {
        if model.is_default {
            plan.held.push(Held {
                model_id: model.model_id.clone(),
                reason: HELD_DEFAULT,
            });
        } else if model.published && needs_model && published_left <= 1 {
            plan.held.push(Held {
                model_id: model.model_id.clone(),
                reason: HELD_LAST_PUBLISHED,
            });
        } else {
            if model.published {
                published_left -= 1;
            }
            plan.retire.push(model.model_id.clone());
        }
    }
    plan
}

/// The model a run on `provider` gets when it names none: the Azure
/// deployment, otherwise the first published model.
pub fn default_model_id(provider: &ProviderRow) -> Option<&str> {
    provider
        .deployment
        .as_deref()
        .or_else(|| provider.model_ids.first().map(String::as_str))
}

fn needs_model(kind: &str) -> bool {
    kind != "mock"
}

// ---------------------------------------------------------------------------
// Rows
// ---------------------------------------------------------------------------

const MODEL_COLUMNS: &str = "m.id::text AS id, m.provider_id::text AS provider_id, \
     p.code AS provider_code, m.model_id, m.label, m.owned_by, m.vendor_created_at, \
     m.context_window, m.max_output_tokens, m.capabilities::text AS capabilities, m.source, \
     m.published, m.first_seen_at, m.last_seen_at, m.retired_at, m.created_at, m.updated_at";

/// `MODEL_COLUMNS` plus the price in force now (`price_*`, all NULL when the
/// model has none).
fn model_select() -> String {
    format!(
        "SELECT {MODEL_COLUMNS}, {} \
         FROM global_catalog.ai_models m \
         JOIN global_catalog.ai_providers p ON p.id = m.provider_id \
         LEFT JOIN LATERAL ( \
             SELECT * FROM global_catalog.ai_model_prices pr \
             WHERE pr.model_ref = m.id AND pr.effective_at <= NOW() \
             ORDER BY pr.effective_at DESC, pr.created_at DESC, pr.id DESC LIMIT 1 \
         ) pr ON TRUE",
        model_prices::price_columns("price_")
    )
}

/// One `ai_models` row with its price in force.
#[derive(Debug, Clone)]
pub struct ModelRow {
    pub id: Uuid,
    pub provider_id: Uuid,
    pub provider_code: String,
    pub model_id: String,
    pub label: String,
    pub owned_by: Option<String>,
    pub vendor_created_at: Option<DateTime<Utc>>,
    pub context_window: Option<i32>,
    pub max_output_tokens: Option<i32>,
    pub capabilities: lm::ProviderCapabilities,
    pub source: String,
    pub published: bool,
    pub first_seen_at: DateTime<Utc>,
    pub last_seen_at: Option<DateTime<Utc>>,
    pub retired_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub price: Option<PriceRow>,
}

impl ModelRow {
    fn from_row(row: &sea_orm::QueryResult) -> Result<Self, AdminError> {
        Ok(ModelRow {
            id: sql::uuid_col(row, "id")?,
            provider_id: sql::uuid_col(row, "provider_id")?,
            provider_code: sql::get(row, "provider_code")?,
            model_id: sql::get(row, "model_id")?,
            label: sql::get(row, "label")?,
            owned_by: sql::get(row, "owned_by")?,
            vendor_created_at: sql::get(row, "vendor_created_at")?,
            context_window: sql::get(row, "context_window")?,
            max_output_tokens: sql::get(row, "max_output_tokens")?,
            capabilities: {
                let raw: String = sql::get(row, "capabilities")?;
                serde_json::from_str(&raw).unwrap_or_default()
            },
            source: sql::get(row, "source")?,
            published: sql::get(row, "published")?,
            first_seen_at: sql::get(row, "first_seen_at")?,
            last_seen_at: sql::get(row, "last_seen_at")?,
            retired_at: sql::get(row, "retired_at")?,
            created_at: sql::get(row, "created_at")?,
            updated_at: sql::get(row, "updated_at")?,
            price: PriceRow::from_row(row, "price_")?,
        })
    }

    /// Wire shape. `is_default` is whether a run that names no model gets
    /// this one.
    fn json(&self, default_model: Option<&str>) -> JsonValue {
        let iso = crate::render::format_utc_isoformat;
        json!({
            "id": self.id.to_string(),
            "provider_id": self.provider_id.to_string(),
            "provider_code": self.provider_code,
            "model_id": self.model_id,
            "label": self.label,
            "owned_by": self.owned_by,
            "vendor_created_at": self.vendor_created_at.map(iso),
            "context_window": self.context_window,
            "max_output_tokens": self.max_output_tokens,
            "capabilities": self.capabilities,
            "source": self.source,
            "published": self.published,
            "is_default": self.published && default_model == Some(self.model_id.as_str()),
            "first_seen_at": iso(self.first_seen_at),
            "last_seen_at": self.last_seen_at.map(iso),
            "retired_at": self.retired_at.map(iso),
            "price": self.price.as_ref().map(PriceRow::json),
            "created_at": iso(self.created_at),
            "updated_at": iso(self.updated_at),
        })
    }
}

async fn fetch_model<C: ConnectionTrait>(conn: &C, id: Uuid) -> Result<ModelRow, AdminError> {
    let row = conn
        .query_one(sql::stmt(
            format!("{} WHERE m.id = $1::uuid", model_select()),
            vec![Value::from(id.to_string())],
        ))
        .await?
        .ok_or_else(|| AdminError::not_found("AI model not found"))?;
    ModelRow::from_row(&row)
}

async fn provider_models<C: ConnectionTrait>(
    conn: &C,
    provider_id: Uuid,
) -> Result<Vec<ModelRow>, AdminError> {
    let rows = conn
        .query_all(sql::stmt(
            format!(
                "{} WHERE m.provider_id = $1::uuid ORDER BY m.model_id ASC",
                model_select()
            ),
            vec![Value::from(provider_id.to_string())],
        ))
        .await?;
    rows.iter().map(ModelRow::from_row).collect()
}

/// The provider id of a model, read before the provider row is locked (the
/// lock order is always provider, then model).
async fn provider_of<C: ConnectionTrait>(conn: &C, model: Uuid) -> Result<Uuid, AdminError> {
    let row = conn
        .query_one(sql::stmt(
            "SELECT provider_id::text AS provider_id FROM global_catalog.ai_models \
             WHERE id = $1::uuid",
            vec![Value::from(model.to_string())],
        ))
        .await?
        .ok_or_else(|| AdminError::not_found("AI model not found"))?;
    sql::uuid_col(&row, "provider_id")
}

/// After a commit that changed what the default provider serves: bind it in
/// this process now. Other processes follow through `lm_sync`.
async fn rebind(registry: &DbRegistry, provider_id: Uuid) {
    match providers::fetch_row(&registry.catalog, provider_id).await {
        Ok(row) => providers::rebind_if_default(&row).await,
        Err(error) => tracing::warn!(%error, "could not re-read the provider after a model change"),
    }
}

// ---------------------------------------------------------------------------
// Input validation
// ---------------------------------------------------------------------------

fn clean_model_id(raw: &str) -> Result<String, AdminError> {
    let id = raw.trim();
    if id.is_empty()
        || id.chars().count() > MAX_MODEL_ID_CHARS
        || id.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(AdminError::invalid(
            "model_id must be 1-127 characters without whitespace",
        ));
    }
    Ok(id.to_string())
}

fn clean_label(raw: &str) -> Result<String, AdminError> {
    validate::clean_text("label", raw, 200, false)
}

fn capabilities_text(capabilities: &lm::ProviderCapabilities) -> String {
    serde_json::to_string(capabilities).unwrap_or_else(|_| "{}".into())
}

/// Distinguishes an absent field from an explicit `null`.
fn present<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

/// `GET /ai/providers/{id}/models?published=&retired=`
pub async fn list(
    State(state): State<AppState>,
    _admin: AdminPrincipal,
    Path(id): Path<String>,
    AdminQuery(query): AdminQuery,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let provider_id = sql::parse_uuid(&id, "provider id")?;
    let published = query.flag("published")?;
    let retired = query.flag("retired")?;
    let provider = providers::fetch_row(&registry.catalog, provider_id).await?;
    let default_model = default_model_id(&provider);
    let mut models = provider_models(&registry.catalog, provider_id).await?;
    models.retain(|model| {
        published.is_none_or(|want| model.published == want)
            && retired.is_none_or(|want| model.retired_at.is_some() == want)
    });
    // Published models first, in the order the provider serves them; then the
    // rest by id.
    let position = |model: &ModelRow| {
        provider
            .model_ids
            .iter()
            .position(|listed| listed == &model.model_id)
            .unwrap_or(usize::MAX)
    };
    models.sort_by(|a, b| {
        position(a)
            .cmp(&position(b))
            .then_with(|| a.model_id.cmp(&b.model_id))
    });
    Ok(Json(json!({
        "provider": {
            "id": provider.id.to_string(),
            "code": provider.code,
            "kind": provider.kind,
            "default_model_id": default_model,
        },
        "items": models.iter().map(|model| model.json(default_model)).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateModel {
    model_id: String,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    owned_by: Option<String>,
    #[serde(default)]
    context_window: Option<i32>,
    #[serde(default)]
    max_output_tokens: Option<i32>,
    #[serde(default)]
    capabilities: Option<lm::ProviderCapabilities>,
    /// Publish it at once; default false.
    #[serde(default)]
    publish: bool,
    /// Why, for the audit log.
    #[serde(default)]
    reason: Option<String>,
}

/// `POST /ai/providers/{id}/models`: add a model by hand.
pub async fn create(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    Path(id): Path<String>,
    AdminJson(body): AdminJson<CreateModel>,
) -> Result<(StatusCode, Json<JsonValue>), AdminError> {
    let registry = registry(&state)?;
    let provider_id = sql::parse_uuid(&id, "provider id")?;
    let reason = reason::clean(body.reason.as_deref())?;
    let model_id = clean_model_id(&body.model_id)?;
    let label = match body
        .label
        .as_deref()
        .map(str::trim)
        .filter(|l| !l.is_empty())
    {
        Some(label) => clean_label(label)?,
        None => model_id.clone(),
    };
    let owned_by = match body
        .owned_by
        .as_deref()
        .map(str::trim)
        .filter(|o| !o.is_empty())
    {
        Some(owner) => Some(validate::clean_text("owned_by", owner, 120, false)?),
        None => None,
    };
    let (max_output_tokens, context_window) =
        providers::validate_limits(body.max_output_tokens, body.context_window)?;
    let capabilities = body.capabilities.unwrap_or_default();

    let tx = registry.catalog.begin().await?;
    let provider = providers::fetch_locked(&tx, provider_id).await?;
    let exists = tx
        .query_one(sql::stmt(
            "SELECT 1 AS one FROM global_catalog.ai_models \
             WHERE provider_id = $1::uuid AND model_id = $2",
            vec![
                Value::from(provider_id.to_string()),
                Value::from(model_id.clone()),
            ],
        ))
        .await?;
    if exists.is_some() {
        return Err(AdminError::conflict(
            "this provider already has a model with this id",
        ));
    }
    let new_id = Uuid::new_v4();
    tx.execute(sql::stmt(
        "INSERT INTO global_catalog.ai_models \
         (id, provider_id, model_id, label, owned_by, context_window, max_output_tokens, \
          capabilities, source, published) \
         VALUES ($1::uuid, $2::uuid, $3, $4, $5, $6, $7, $8::jsonb, 'manual', FALSE)",
        vec![
            Value::from(new_id.to_string()),
            Value::from(provider_id.to_string()),
            Value::from(model_id.clone()),
            Value::from(label.clone()),
            Value::from(owned_by.clone()),
            Value::from(context_window),
            Value::from(max_output_tokens),
            Value::from(capabilities_text(&capabilities)),
        ],
    ))
    .await?;
    if body.publish {
        let mut ids = provider.model_ids.clone();
        ids.push(model_id.clone());
        providers::write_served(&tx, &provider, ids, provider.deployment.clone()).await?;
    }
    audit::record(
        &tx,
        &admin,
        "ai_model.create",
        "ai_model",
        &new_id.to_string(),
        noted(
            json!({
                "provider_code": provider.code,
                "model_id": model_id,
                "label": label,
                "context_window": context_window,
                "max_output_tokens": max_output_tokens,
                "capabilities": capabilities,
                "published": body.publish,
            }),
            &reason,
        ),
    )
    .await?;
    let provider = providers::fetch_row(&tx, provider_id).await?;
    let model = fetch_model(&tx, new_id).await?;
    tx.commit().await?;
    if body.publish {
        providers::rebind_if_default(&provider).await;
    }
    Ok((
        StatusCode::CREATED,
        Json(model.json(default_model_id(&provider))),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateModel {
    #[serde(default)]
    label: Option<String>,
    /// `null` clears the limit, so the provider's applies again.
    #[serde(default, deserialize_with = "present")]
    context_window: Option<Option<i32>>,
    #[serde(default, deserialize_with = "present")]
    max_output_tokens: Option<Option<i32>>,
    /// Replaces the model's capability flags; `{}` means "as the provider".
    #[serde(default)]
    capabilities: Option<lm::ProviderCapabilities>,
    /// Why, for the audit log.
    #[serde(default)]
    reason: Option<String>,
}

/// `PATCH /ai/models/{id}`: label, limits and capability flags.
pub async fn update(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    Path(id): Path<String>,
    AdminJson(body): AdminJson<UpdateModel>,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let model_ref = sql::parse_uuid(&id, "model id")?;
    let reason = reason::clean(body.reason.as_deref())?;
    let provider_id = provider_of(&registry.catalog, model_ref).await?;

    let tx = registry.catalog.begin().await?;
    let provider = providers::fetch_locked(&tx, provider_id).await?;
    let current = fetch_model(&tx, model_ref).await?;
    let label = match body.label.as_deref() {
        Some(label) => clean_label(label)?,
        None => current.label.clone(),
    };
    let (max_output_tokens, context_window) = providers::validate_limits(
        body.max_output_tokens.unwrap_or(current.max_output_tokens),
        body.context_window.unwrap_or(current.context_window),
    )?;
    let capabilities = body.capabilities.unwrap_or(current.capabilities);
    tx.execute(sql::stmt(
        "UPDATE global_catalog.ai_models SET label = $2, context_window = $3, \
         max_output_tokens = $4, capabilities = $5::jsonb, updated_at = NOW() \
         WHERE id = $1::uuid",
        vec![
            Value::from(model_ref.to_string()),
            Value::from(label.clone()),
            Value::from(context_window),
            Value::from(max_output_tokens),
            Value::from(capabilities_text(&capabilities)),
        ],
    ))
    .await?;
    // A published model's limits travel in the provider's settings: bump the
    // provider so every process re-reads them.
    if current.published {
        providers::touch(&tx, provider_id).await?;
    }
    audit::record(
        &tx,
        &admin,
        "ai_model.update",
        "ai_model",
        &model_ref.to_string(),
        noted(
            json!({
                "provider_code": provider.code,
                "model_id": current.model_id,
                "label": label,
                "context_window": context_window,
                "max_output_tokens": max_output_tokens,
                "capabilities": capabilities,
            }),
            &reason,
        ),
    )
    .await?;
    let model = fetch_model(&tx, model_ref).await?;
    tx.commit().await?;
    if current.published {
        rebind(registry, provider_id).await;
    }
    Ok(Json(model.json(default_model_id(&provider))))
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct PublishModel {
    /// Make it the model a run gets when it names none.
    #[serde(default)]
    make_default: bool,
    /// Why, for the audit log.
    #[serde(default)]
    reason: Option<String>,
}

/// The served list with `model_id` first (and, for Azure, as the deployment).
fn promoted(provider: &ProviderRow, model_id: &str) -> (Vec<String>, Option<String>) {
    let mut ids: Vec<String> = provider
        .model_ids
        .iter()
        .filter(|listed| listed.as_str() != model_id)
        .cloned()
        .collect();
    ids.insert(0, model_id.to_string());
    let deployment = provider.deployment.as_ref().map(|_| model_id.to_string());
    (ids, deployment)
}

/// `POST /ai/models/{id}/publish`
pub async fn publish(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    Path(id): Path<String>,
    body: axum::body::Bytes,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let model_ref = sql::parse_uuid(&id, "model id")?;
    // The body is optional: none at all publishes without changing the default.
    let body = if body.iter().all(u8::is_ascii_whitespace) {
        PublishModel::default()
    } else {
        json_body(&body, MAX_BODY_BYTES).map_err(|fault| {
            AdminError::Invalid(match fault {
                BodyFault::TooLarge => "the body is too large".into(),
                BodyFault::Unreadable(why) => why,
            })
        })?
    };
    let make_default = body.make_default;
    let reason = reason::clean(body.reason.as_deref())?;
    let provider_id = provider_of(&registry.catalog, model_ref).await?;

    let tx = registry.catalog.begin().await?;
    let provider = providers::fetch_locked(&tx, provider_id).await?;
    let current = fetch_model(&tx, model_ref).await?;
    if current.retired_at.is_some() {
        return Err(retired_error(&current.model_id));
    }
    let listed = provider.model_ids.contains(&current.model_id);
    let (ids, deployment) = if make_default {
        promoted(&provider, &current.model_id)
    } else if listed {
        (provider.model_ids.clone(), provider.deployment.clone())
    } else {
        let mut ids = provider.model_ids.clone();
        ids.push(current.model_id.clone());
        (ids, provider.deployment.clone())
    };
    let changed = ids != provider.model_ids || deployment != provider.deployment;
    if changed {
        providers::write_served(&tx, &provider, ids, deployment).await?;
    }
    audit::record(
        &tx,
        &admin,
        "ai_model.publish",
        "ai_model",
        &model_ref.to_string(),
        noted(
            json!({
                "provider_code": provider.code,
                "model_id": current.model_id,
                "make_default": make_default,
                "changed": changed,
            }),
            &reason,
        ),
    )
    .await?;
    let provider = providers::fetch_row(&tx, provider_id).await?;
    let model = fetch_model(&tx, model_ref).await?;
    tx.commit().await?;
    if changed {
        providers::rebind_if_default(&provider).await;
    }
    Ok(Json(model.json(default_model_id(&provider))))
}

/// The served list without `model_id`; an Azure provider whose deployment it
/// was moves to the next model. `None` when nothing would be left for a
/// provider that needs a model.
fn without(provider: &ProviderRow, model_id: &str) -> Option<(Vec<String>, Option<String>)> {
    let ids: Vec<String> = provider
        .model_ids
        .iter()
        .filter(|listed| listed.as_str() != model_id)
        .cloned()
        .collect();
    if ids.is_empty() && needs_model(&provider.kind) {
        return None;
    }
    let deployment = match provider.deployment.as_deref() {
        Some(current) if current == model_id => ids.first().cloned(),
        other => other.map(str::to_string),
    };
    Some((ids, deployment))
}

/// `POST /ai/models/{id}/hide`
pub async fn hide(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    Path(id): Path<String>,
    OptionalReason(reason): OptionalReason,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let model_ref = sql::parse_uuid(&id, "model id")?;
    let provider_id = provider_of(&registry.catalog, model_ref).await?;

    let tx = registry.catalog.begin().await?;
    let provider = providers::fetch_locked(&tx, provider_id).await?;
    let current = fetch_model(&tx, model_ref).await?;
    let changed = provider.model_ids.contains(&current.model_id);
    if changed {
        let Some((ids, deployment)) = without(&provider, &current.model_id) else {
            return Err(AdminError::refused_conflict(
                CODE_LAST_PUBLISHED,
                "this is the provider's only published model; publish another one first",
                json!({ "model_id": current.model_id }),
            ));
        };
        providers::write_served(&tx, &provider, ids, deployment).await?;
    }
    audit::record(
        &tx,
        &admin,
        "ai_model.hide",
        "ai_model",
        &model_ref.to_string(),
        noted(
            json!({
                "provider_code": provider.code,
                "model_id": current.model_id,
                "changed": changed,
            }),
            &reason,
        ),
    )
    .await?;
    let provider = providers::fetch_row(&tx, provider_id).await?;
    let model = fetch_model(&tx, model_ref).await?;
    tx.commit().await?;
    if changed {
        providers::rebind_if_default(&provider).await;
    }
    Ok(Json(model.json(default_model_id(&provider))))
}

/// `POST /ai/models/{id}/restore`: clear the retired mark. The model comes
/// back unpublished and hand-managed, so the next refresh does not retire it
/// again.
pub async fn restore(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    Path(id): Path<String>,
    OptionalReason(reason): OptionalReason,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let model_ref = sql::parse_uuid(&id, "model id")?;
    let provider_id = provider_of(&registry.catalog, model_ref).await?;

    let tx = registry.catalog.begin().await?;
    let provider = providers::fetch_locked(&tx, provider_id).await?;
    let current = fetch_model(&tx, model_ref).await?;
    let changed = current.retired_at.is_some();
    if changed {
        tx.execute(sql::stmt(
            "UPDATE global_catalog.ai_models SET retired_at = NULL, source = 'manual', \
             updated_at = NOW() WHERE id = $1::uuid",
            vec![Value::from(model_ref.to_string())],
        ))
        .await?;
    }
    audit::record(
        &tx,
        &admin,
        "ai_model.restore",
        "ai_model",
        &model_ref.to_string(),
        noted(
            json!({
                "provider_code": provider.code,
                "model_id": current.model_id,
                "changed": changed,
            }),
            &reason,
        ),
    )
    .await?;
    let model = fetch_model(&tx, model_ref).await?;
    tx.commit().await?;
    Ok(Json(model.json(default_model_id(&provider))))
}

/// `POST /ai/providers/{id}/models/refresh`: read the vendor's model list with
/// the provider's stored key and write it into the catalogue.
pub async fn refresh(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    Path(id): Path<String>,
    OptionalReason(reason): OptionalReason,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let provider_id = sql::parse_uuid(&id, "provider id")?;
    let preview = providers::fetch_row(&registry.catalog, provider_id).await?;
    // The network call happens before any transaction is open.
    let listing = discovery::list_for_provider(&preview).await?;

    let tx = registry.catalog.begin().await?;
    let provider = providers::fetch_locked(&tx, provider_id).await?;
    // The list belongs to the address that was asked.
    if provider.endpoint != preview.endpoint {
        return Err(AdminError::conflict(
            "the provider's endpoint changed during the refresh; refresh again",
        ));
    }
    let default_model = default_model_id(&provider).map(str::to_string);
    let existing = provider_models(&tx, provider_id).await?;
    let known: Vec<Known> = existing
        .iter()
        .map(|model| Known {
            model_id: model.model_id.clone(),
            from_discovery: model.source == SOURCE_DISCOVERY,
            published: model.published,
            retired: model.retired_at.is_some(),
            is_default: default_model.as_deref() == Some(model.model_id.as_str()),
        })
        .collect();
    let plan = plan_refresh(
        &known,
        &listing.models,
        listing.truncated,
        needs_model(&provider.kind),
    );

    let vendor_created = |model: &discovery::Model| -> Option<String> {
        model
            .created
            .as_deref()
            .and_then(|raw| DateTime::parse_from_rfc3339(raw).ok())
            .map(|at| sql::ts_param(at.with_timezone(&Utc)))
    };
    for model in &plan.add {
        tx.execute(sql::stmt(
            "INSERT INTO global_catalog.ai_models \
             (id, provider_id, model_id, label, owned_by, vendor_created_at, source, \
              published, last_seen_at) \
             VALUES ($1::uuid, $2::uuid, $3, $4, $5, $6::timestamptz, 'discovery', FALSE, NOW()) \
             ON CONFLICT (provider_id, model_id) DO NOTHING",
            vec![
                Value::from(Uuid::new_v4().to_string()),
                Value::from(provider_id.to_string()),
                Value::from(model.id.clone()),
                Value::from(model.label.clone()),
                Value::from(model.owned_by.clone()),
                Value::from(vendor_created(model)),
            ],
        ))
        .await?;
    }
    for model in &plan.seen {
        // The operator's label stands; what the vendor reports is refreshed.
        tx.execute(sql::stmt(
            "UPDATE global_catalog.ai_models SET last_seen_at = NOW(), \
             owned_by = COALESCE($3, owned_by), \
             vendor_created_at = COALESCE($4::timestamptz, vendor_created_at), \
             updated_at = NOW() \
             WHERE provider_id = $1::uuid AND model_id = $2",
            vec![
                Value::from(provider_id.to_string()),
                Value::from(model.id.clone()),
                Value::from(model.owned_by.clone()),
                Value::from(vendor_created(model)),
            ],
        ))
        .await?;
    }
    if !plan.restore.is_empty() {
        tx.execute(sql::stmt(
            "UPDATE global_catalog.ai_models SET retired_at = NULL, updated_at = NOW() \
             WHERE provider_id = $1::uuid AND model_id = ANY($2::text[])",
            vec![
                Value::from(provider_id.to_string()),
                Value::from(plan.restore.clone()),
            ],
        ))
        .await?;
    }
    let mut retired = Vec::with_capacity(plan.retire.len());
    if !plan.retire.is_empty() {
        let was_published = |model_id: &str| provider.model_ids.iter().any(|m| m == model_id);
        for model_id in &plan.retire {
            retired.push(json!({
                "model_id": model_id,
                "was_published": was_published(model_id),
            }));
        }
        // Stop serving them first (the trigger unpublishes), then mark them.
        let ids: Vec<String> = provider
            .model_ids
            .iter()
            .filter(|listed| !plan.retire.contains(listed))
            .cloned()
            .collect();
        if ids != provider.model_ids {
            providers::write_served(&tx, &provider, ids, provider.deployment.clone()).await?;
        }
        tx.execute(sql::stmt(
            "UPDATE global_catalog.ai_models SET retired_at = NOW(), published = FALSE, \
             updated_at = NOW() \
             WHERE provider_id = $1::uuid AND model_id = ANY($2::text[])",
            vec![
                Value::from(provider_id.to_string()),
                Value::from(plan.retire.clone()),
            ],
        ))
        .await?;
    }
    let ids = |models: &[discovery::Model]| -> Vec<String> {
        models.iter().map(|model| model.id.clone()).collect()
    };
    let held: Vec<JsonValue> = plan
        .held
        .iter()
        .map(|held| json!({ "model_id": held.model_id, "reason": held.reason }))
        .collect();
    let summary = json!({
        "host": listing.host,
        "truncated": listing.truncated,
        "listed": listing.models.len(),
        "seen": plan.seen.len(),
        "added": ids(&plan.add),
        "restored": plan.restore,
        "retired": retired,
        "held": held,
        "retire_skipped": plan.retire_skipped,
        "skipped": plan.skipped,
    });
    // Host and counts only: never the key, never the vendor's answer.
    audit::record(
        &tx,
        &admin,
        "ai_model.refresh",
        "ai_provider",
        &provider_id.to_string(),
        noted(
            json!({
                "code": provider.code,
                "host": listing.host,
                "truncated": listing.truncated,
                "listed": listing.models.len(),
                "added": plan.add.len(),
                "restored": plan.restore.len(),
                "retired": plan.retire,
                "held": plan.held.iter().map(|held| held.model_id.clone()).collect::<Vec<_>>(),
                "retire_skipped": plan.retire_skipped,
            }),
            &reason,
        ),
    )
    .await?;
    tx.commit().await?;
    if !plan.retire.is_empty() {
        rebind(registry, provider_id).await;
    }
    Ok(Json(summary))
}

// ---------------------------------------------------------------------------
// What a run is told when its model is not offered
// ---------------------------------------------------------------------------

/// Why a model a run named is not offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotOffered {
    /// In the catalogue, not published.
    Hidden,
    /// The vendor no longer lists it.
    Retired,
    /// Not in the catalogue of the provider in use.
    Unknown,
}

impl NotOffered {
    pub fn code(self) -> &'static str {
        match self {
            NotOffered::Hidden => "MODEL_NOT_PUBLISHED",
            NotOffered::Retired => "MODEL_RETIRED",
            NotOffered::Unknown => "MODEL_NOT_IN_CATALOG",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            NotOffered::Hidden => "This model is not offered at the moment. Pick another model.",
            NotOffered::Retired => {
                "This model has been retired by its provider. Pick another model."
            }
            NotOffered::Unknown => "model_id is not in the configured model catalog",
        }
    }
}

/// Classify a catalogue row's state (`None` when there is no row).
pub fn classify_not_offered(row: Option<(bool, bool)>) -> NotOffered {
    match row {
        Some((_, true)) => NotOffered::Retired,
        Some((false, false)) => NotOffered::Hidden,
        // Published in the catalogue yet not in the live list: the process has
        // not adopted the change yet. Treat it as not offered for now.
        Some((true, false)) => NotOffered::Hidden,
        None => NotOffered::Unknown,
    }
}

/// A model's `(published, retired)` in the catalogue of the provider with
/// `provider_code`, or `None` when it has no row there.
pub async fn catalogue_state(
    registry: &DbRegistry,
    provider_code: &str,
    model_id: &str,
) -> Result<Option<(bool, bool)>, AdminError> {
    let row = registry
        .catalog
        .query_one(sql::stmt(
            "SELECT m.published, (m.retired_at IS NOT NULL) AS retired \
             FROM global_catalog.ai_models m \
             JOIN global_catalog.ai_providers p ON p.id = m.provider_id \
             WHERE p.code = $1 AND m.model_id = $2",
            vec![
                Value::from(provider_code.to_string()),
                Value::from(model_id.to_string()),
            ],
        ))
        .await?;
    row.map(|row| Ok((sql::get(&row, "published")?, sql::get(&row, "retired")?)))
        .transpose()
}

/// Why `model_id` of the provider with `provider_code` is not offered. A
/// database that cannot answer reads as unknown: the run is refused either
/// way, only the wording differs.
pub async fn why_not_offered(
    registry: &DbRegistry,
    provider_code: &str,
    model_id: &str,
) -> NotOffered {
    classify_not_offered(
        catalogue_state(registry, provider_code, model_id)
            .await
            .unwrap_or_default(),
    )
}

/// Refuse to list a retired model again through a provider edit: it has to be
/// restored first. `added` are the ids the edit newly lists.
pub(super) async fn refuse_retired<C: ConnectionTrait>(
    conn: &C,
    provider_id: Uuid,
    added: Vec<String>,
) -> Result<(), AdminError> {
    if added.is_empty() {
        return Ok(());
    }
    let row = conn
        .query_one(sql::stmt(
            "SELECT model_id FROM global_catalog.ai_models \
             WHERE provider_id = $1::uuid AND model_id = ANY($2::text[]) \
               AND retired_at IS NOT NULL ORDER BY model_id LIMIT 1",
            vec![Value::from(provider_id.to_string()), Value::from(added)],
        ))
        .await?;
    match row {
        None => Ok(()),
        Some(row) => Err(retired_error(&sql::get::<String>(&row, "model_id")?)),
    }
}

fn retired_error(model_id: &str) -> AdminError {
    AdminError::refused_conflict(
        CODE_RETIRED,
        "this model is retired: the provider no longer lists it; restore it first",
        json!({ "model_id": model_id }),
    )
}

#[cfg(test)]
mod tests;
