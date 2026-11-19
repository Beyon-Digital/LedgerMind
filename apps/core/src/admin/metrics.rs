//! `GET /metrics/overview` — platform KPIs computed on demand — and
//! `GET /tenants/{id}/ai-usage`, one workspace's AI usage.
//!
//! There are no platform usage tables: everything derives from
//! `global_catalog` (tenants, users, subscriptions, prices). AI usage reads
//! `ai_runs` (chat and trigger runs) and `agent_eval_runs` (eval spend, kept
//! as its own series) inside the tenant schema through the normal tenant
//! routing. In the overview it is best-effort: it samples up to
//! [`AI_TENANT_CAP`] ACTIVE tenant schemas (the newest first) and skips any
//! tenant that errors or times out, so its top-workspaces list ranks only the
//! sampled workspaces.

use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

use axum::{
    extract::{Path, State},
    Json,
};
use chrono::{DateTime, Duration as ChronoDuration, NaiveDate, NaiveTime, Utc};
use futures::StreamExt;
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DbBackend, Statement, Value};
use serde_json::{json, Value as JsonValue};
use uuid::Uuid;

use super::{
    auth::AdminPrincipal, error::AdminError, registry, sql, tenants::DERIVED_STATUS, AdminQuery,
};
use crate::{
    auth::TenantContext,
    db::{self, DbRegistry},
    errors::PersistenceError,
    render, AppState,
};

pub const AI_TENANT_CAP: i64 = 200;
const AI_CONCURRENCY: usize = 4;
const AI_TENANT_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_DAYS: i64 = 30;

/// `days` query parameter: 1..=365, default 30.
pub fn parse_days(raw: Option<&str>) -> Result<i64, AdminError> {
    let Some(raw) = raw else {
        return Ok(DEFAULT_DAYS);
    };
    let days: i64 = raw
        .parse()
        .map_err(|_| AdminError::invalid("days must be an integer between 1 and 365"))?;
    if !(1..=365).contains(&days) {
        return Err(AdminError::invalid(
            "days must be an integer between 1 and 365",
        ));
    }
    Ok(days)
}

/// First instant (UTC midnight) of a `days`-day window that ends today.
pub fn window_start(today: NaiveDate, days: i64) -> DateTime<Utc> {
    (today - ChronoDuration::days(days - 1))
        .and_time(NaiveTime::MIN)
        .and_utc()
}

/// One entry per calendar day in the window, oldest first, zero-filled.
pub fn zero_fill(days: i64, today: NaiveDate, counts: &HashMap<String, i64>) -> Vec<JsonValue> {
    (0..days)
        .map(|offset| {
            let date = (today - ChronoDuration::days(days - 1 - offset))
                .format("%Y-%m-%d")
                .to_string();
            let count = counts.get(&date).copied().unwrap_or(0);
            json!({ "date": date, "count": count })
        })
        .collect()
}

/// Monthly recurring revenue per currency from `(currency, interval, total)`
/// rows of ACTIVE + PAST_DUE subscriptions. Yearly totals are summed first and
/// divided by 12 once, so the only rounding is the final 4-dp rendering.
pub fn mrr_by_currency(rows: &[(String, String, Decimal)]) -> BTreeMap<String, Decimal> {
    let mut monthly: BTreeMap<String, Decimal> = BTreeMap::new();
    let mut yearly: BTreeMap<String, Decimal> = BTreeMap::new();
    for (currency, interval, total) in rows {
        let bucket = if interval == "YEAR" {
            &mut yearly
        } else {
            &mut monthly
        };
        *bucket.entry(currency.clone()).or_insert(Decimal::ZERO) += *total;
    }
    let mut out: BTreeMap<String, Decimal> = BTreeMap::new();
    for (currency, total) in monthly {
        *out.entry(currency).or_insert(Decimal::ZERO) += total;
    }
    for (currency, total) in yearly {
        *out.entry(currency).or_insert(Decimal::ZERO) += total / Decimal::from(12);
    }
    out
}

/// One chat-run usage group: what served the runs and what they cost.
///
/// `provider_id` and `model_id` are the recorded effective values, falling
/// back to the run's selector for runs older than the accounting columns and
/// to `"unknown"` when neither was recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageRow {
    pub provider_id: String,
    pub model_id: String,
    pub runs: i64,
    pub tokens: i64,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
}

/// One eval-run usage group (`agent_eval_runs`), labelled with the provider
/// and model the workspace recorded for the run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvalUsageRow {
    pub provider: String,
    pub model: String,
    pub runs: i64,
    pub tokens: i64,
}

/// One workspace's AI usage in a window: chat runs and eval runs, kept apart.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TenantAiUsage {
    pub chat: Vec<UsageRow>,
    pub eval: Vec<EvalUsageRow>,
}

fn saturating_sum(values: impl Iterator<Item = i64>) -> i64 {
    values.fold(0, i64::saturating_add)
}

impl TenantAiUsage {
    pub fn runs(&self) -> i64 {
        saturating_sum(self.chat.iter().map(|row| row.runs))
    }

    pub fn tokens(&self) -> i64 {
        saturating_sum(self.chat.iter().map(|row| row.tokens))
    }

    pub fn prompt_tokens(&self) -> i64 {
        saturating_sum(self.chat.iter().map(|row| row.prompt_tokens))
    }

    pub fn completion_tokens(&self) -> i64 {
        saturating_sum(self.chat.iter().map(|row| row.completion_tokens))
    }

    pub fn eval_runs(&self) -> i64 {
        saturating_sum(self.eval.iter().map(|row| row.runs))
    }

    pub fn eval_tokens(&self) -> i64 {
        saturating_sum(self.eval.iter().map(|row| row.tokens))
    }
}

/// Fold chat usage rows by `(provider_id, model_id)`, ordered by runs
/// descending, then provider and model ascending.
pub fn merge_usage(parts: &[Vec<UsageRow>]) -> Vec<UsageRow> {
    let mut groups: BTreeMap<(String, String), [i64; 4]> = BTreeMap::new();
    for row in parts.iter().flatten() {
        let entry = groups
            .entry((row.provider_id.clone(), row.model_id.clone()))
            .or_insert([0; 4]);
        entry[0] = entry[0].saturating_add(row.runs);
        entry[1] = entry[1].saturating_add(row.tokens);
        entry[2] = entry[2].saturating_add(row.prompt_tokens);
        entry[3] = entry[3].saturating_add(row.completion_tokens);
    }
    let mut merged: Vec<UsageRow> = groups
        .into_iter()
        .map(
            |((provider_id, model_id), [runs, tokens, prompt_tokens, completion_tokens])| {
                UsageRow {
                    provider_id,
                    model_id,
                    runs,
                    tokens,
                    prompt_tokens,
                    completion_tokens,
                }
            },
        )
        .collect();
    merged.sort_by(|a, b| {
        b.runs
            .cmp(&a.runs)
            .then_with(|| a.provider_id.cmp(&b.provider_id))
            .then_with(|| a.model_id.cmp(&b.model_id))
    });
    merged
}

/// Fold eval usage rows by `(provider, model)`, ordered like [`merge_usage`].
pub fn merge_eval_usage(parts: &[Vec<EvalUsageRow>]) -> Vec<EvalUsageRow> {
    let mut groups: BTreeMap<(String, String), (i64, i64)> = BTreeMap::new();
    for row in parts.iter().flatten() {
        let entry = groups
            .entry((row.provider.clone(), row.model.clone()))
            .or_insert((0, 0));
        entry.0 = entry.0.saturating_add(row.runs);
        entry.1 = entry.1.saturating_add(row.tokens);
    }
    let mut merged: Vec<EvalUsageRow> = groups
        .into_iter()
        .map(|((provider, model), (runs, tokens))| EvalUsageRow {
            provider,
            model,
            runs,
            tokens,
        })
        .collect();
    merged.sort_by(|a, b| {
        b.runs
            .cmp(&a.runs)
            .then_with(|| a.provider.cmp(&b.provider))
            .then_with(|| a.model.cmp(&b.model))
    });
    merged
}

/// The overview's original `by_model` shape: chat `(model_id, runs, tokens)`
/// merged across providers, ordered by runs (then model id) descending.
pub fn by_model(rows: &[UsageRow]) -> Vec<(String, i64, i64)> {
    let mut groups: BTreeMap<String, (i64, i64)> = BTreeMap::new();
    for row in rows {
        let entry = groups.entry(row.model_id.clone()).or_insert((0, 0));
        entry.0 = entry.0.saturating_add(row.runs);
        entry.1 = entry.1.saturating_add(row.tokens);
    }
    let mut merged: Vec<(String, i64, i64)> = groups
        .into_iter()
        .map(|(model, (runs, tokens))| (model, runs, tokens))
        .collect();
    merged.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    merged
}

/// One sampled workspace's usage, as the overview fan-out collects it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TenantUsageSample {
    pub tenant_id: String,
    pub name: String,
    pub usage: TenantAiUsage,
}

/// One entry of the overview's top-workspaces list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TenantRank {
    pub tenant_id: String,
    pub name: String,
    pub runs: i64,
    pub tokens: i64,
    pub eval_runs: i64,
    pub eval_tokens: i64,
}

/// How many workspaces the overview ranks.
pub const TOP_TENANTS: usize = 10;

/// The `limit` workspaces with the most chat plus eval tokens, then the most
/// chat plus eval runs, then by tenant id ascending. A workspace with no run
/// of either kind in the window is not ranked.
pub fn top_tenants(samples: &[TenantUsageSample], limit: usize) -> Vec<TenantRank> {
    let mut ranked: Vec<TenantRank> = samples
        .iter()
        .map(|sample| TenantRank {
            tenant_id: sample.tenant_id.clone(),
            name: sample.name.clone(),
            runs: sample.usage.runs(),
            tokens: sample.usage.tokens(),
            eval_runs: sample.usage.eval_runs(),
            eval_tokens: sample.usage.eval_tokens(),
        })
        .filter(|rank| rank.runs > 0 || rank.eval_runs > 0)
        .collect();
    ranked.sort_by(|a, b| {
        b.tokens
            .saturating_add(b.eval_tokens)
            .cmp(&a.tokens.saturating_add(a.eval_tokens))
            .then_with(|| {
                b.runs
                    .saturating_add(b.eval_runs)
                    .cmp(&a.runs.saturating_add(a.eval_runs))
            })
            .then_with(|| a.tenant_id.cmp(&b.tenant_id))
    });
    ranked.truncate(limit);
    ranked
}

fn usage_rows_json(rows: &[UsageRow]) -> Vec<JsonValue> {
    rows.iter()
        .map(|row| {
            json!({
                "provider_id": row.provider_id,
                "model_id": row.model_id,
                "runs": row.runs,
                "tokens": row.tokens,
                "prompt_tokens": row.prompt_tokens,
                "completion_tokens": row.completion_tokens,
            })
        })
        .collect()
}

fn eval_json(rows: &[EvalUsageRow]) -> JsonValue {
    json!({
        "runs": saturating_sum(rows.iter().map(|row| row.runs)),
        "tokens": saturating_sum(rows.iter().map(|row| row.tokens)),
        "by_provider_model": rows.iter().map(|row| json!({
            "provider_id": row.provider,
            "model_id": row.model,
            "runs": row.runs,
            "tokens": row.tokens,
        })).collect::<Vec<_>>(),
    })
}

const CHAT_USAGE_SQL: &str =
    "SELECT COALESCE(effective_provider_id, provider_id, 'unknown') AS provider_id, \
     COALESCE(effective_model_id, model_id, 'unknown') AS model_id, \
     COUNT(*)::bigint AS runs, \
     COALESCE(SUM(tokens_used), 0)::bigint AS tokens, \
     COALESCE(SUM(prompt_tokens), 0)::bigint AS prompt_tokens, \
     COALESCE(SUM(completion_tokens), 0)::bigint AS completion_tokens \
     FROM ai_runs WHERE started_at >= $1::timestamptz GROUP BY 1, 2";

const EVAL_USAGE_SQL: &str = "SELECT provider, model, COUNT(*)::bigint AS runs, \
     COALESCE(SUM(tokens), 0)::bigint AS tokens \
     FROM agent_eval_runs WHERE created_utc >= $1::timestamptz GROUP BY 1, 2";

async fn read_tenant_usage(
    tx: &sea_orm::DatabaseTransaction,
    since: String,
) -> Result<TenantAiUsage, PersistenceError> {
    // The synthetic context only routes; this read never writes.
    tx.execute_unprepared("SET TRANSACTION READ ONLY")
        .await
        .map_err(db::routing::db_err)?;
    let chat_rows = tx
        .query_all(Statement::from_sql_and_values(
            DbBackend::Postgres,
            CHAT_USAGE_SQL,
            [Value::from(since.clone())],
        ))
        .await
        .map_err(db::routing::db_err)?;
    let mut chat = Vec::with_capacity(chat_rows.len());
    for row in chat_rows {
        let get = |column: &str| row.try_get::<i64>("", column).map_err(db::routing::db_err);
        chat.push(UsageRow {
            provider_id: row
                .try_get::<String>("", "provider_id")
                .map_err(db::routing::db_err)?,
            model_id: row
                .try_get::<String>("", "model_id")
                .map_err(db::routing::db_err)?,
            runs: get("runs")?,
            tokens: get("tokens")?,
            prompt_tokens: get("prompt_tokens")?,
            completion_tokens: get("completion_tokens")?,
        });
    }
    let eval_rows = tx
        .query_all(Statement::from_sql_and_values(
            DbBackend::Postgres,
            EVAL_USAGE_SQL,
            [Value::from(since)],
        ))
        .await
        .map_err(db::routing::db_err)?;
    let mut eval = Vec::with_capacity(eval_rows.len());
    for row in eval_rows {
        eval.push(EvalUsageRow {
            provider: row
                .try_get::<String>("", "provider")
                .map_err(db::routing::db_err)?,
            model: row
                .try_get::<String>("", "model")
                .map_err(db::routing::db_err)?,
            runs: row
                .try_get::<i64>("", "runs")
                .map_err(db::routing::db_err)?,
            tokens: row
                .try_get::<i64>("", "tokens")
                .map_err(db::routing::db_err)?,
        });
    }
    Ok(TenantAiUsage {
        chat: merge_usage(&[chat]),
        eval: merge_eval_usage(&[eval]),
    })
}

/// One workspace's chat and eval usage since `since` (a [`sql::ts_param`]
/// timestamp), read in one read-only tenant transaction. Bounded by
/// [`AI_TENANT_TIMEOUT`]: a workspace database that does not answer in time is
/// a 503 `DEPENDENCY_UNAVAILABLE`.
pub async fn tenant_ai_usage(
    registry: &DbRegistry,
    tenant_id: String,
    since: String,
) -> Result<TenantAiUsage, AdminError> {
    let ctx = TenantContext {
        user_id: "platform-admin".to_string(),
        tenant_id,
        schema_name: String::new(),
        scopes: Vec::new(),
    };
    let work = async {
        let target = db::routing::resolve_target(registry, &ctx).await?;
        db::with_tenant_connection::<TenantAiUsage, PersistenceError, _>(
            registry,
            target,
            move |tx| Box::pin(read_tenant_usage(tx, since)),
        )
        .await
    };
    match tokio::time::timeout(AI_TENANT_TIMEOUT, work).await {
        Ok(result) => result.map_err(AdminError::from),
        Err(_) => Err(AdminError::Unavailable(
            "the workspace database did not answer in time".to_string(),
        )),
    }
}

/// Best-effort overview read: a workspace that errors or times out is skipped.
async fn tenant_usage(
    registry: &DbRegistry,
    tenant_id: String,
    name: String,
    since: String,
) -> Option<TenantUsageSample> {
    let usage = tenant_ai_usage(registry, tenant_id.clone(), since)
        .await
        .ok()?;
    Some(TenantUsageSample {
        tenant_id,
        name,
        usage,
    })
}

struct AiUsage {
    by_provider_model: Vec<UsageRow>,
    eval: Vec<EvalUsageRow>,
    by_tenant: Vec<TenantRank>,
    sampled: i64,
    skipped: i64,
    capped: bool,
}

async fn ai_usage(registry: &DbRegistry, since: DateTime<Utc>) -> AiUsage {
    let empty = AiUsage {
        by_provider_model: Vec::new(),
        eval: Vec::new(),
        by_tenant: Vec::new(),
        sampled: 0,
        skipped: 0,
        capped: false,
    };
    let Ok(rows) = registry
        .catalog
        .query_all(sql::stmt(
            format!(
                "SELECT id::text AS id, name FROM global_catalog.tenants \
                 WHERE status = 'ACTIVE' ORDER BY created_at DESC, id DESC LIMIT {}",
                AI_TENANT_CAP + 1
            ),
            vec![],
        ))
        .await
    else {
        return empty;
    };
    let mut tenants: Vec<(String, String)> = rows
        .iter()
        .filter_map(|row| {
            Some((
                row.try_get::<String>("", "id").ok()?,
                row.try_get::<String>("", "name").ok()?,
            ))
        })
        .collect();
    let capped = i64::try_from(tenants.len()).unwrap_or(i64::MAX) > AI_TENANT_CAP;
    tenants.truncate(usize::try_from(AI_TENANT_CAP).unwrap_or(200));
    let since_param = sql::ts_param(since);
    let results: Vec<Option<TenantUsageSample>> = futures::stream::iter(tenants)
        .map(|(id, name)| tenant_usage(registry, id, name, since_param.clone()))
        .buffer_unordered(AI_CONCURRENCY)
        .collect()
        .await;
    let samples: Vec<TenantUsageSample> = results.iter().flatten().cloned().collect();
    let sampled = i64::try_from(samples.len()).unwrap_or(i64::MAX);
    let skipped = i64::try_from(results.len()).unwrap_or(i64::MAX) - sampled;
    let chat_parts: Vec<Vec<UsageRow>> = samples.iter().map(|s| s.usage.chat.clone()).collect();
    let eval_parts: Vec<Vec<EvalUsageRow>> = samples.iter().map(|s| s.usage.eval.clone()).collect();
    AiUsage {
        by_provider_model: merge_usage(&chat_parts),
        eval: merge_eval_usage(&eval_parts),
        by_tenant: top_tenants(&samples, TOP_TENANTS),
        sampled,
        skipped,
        capped,
    }
}

/// Why a workspace's usage cannot be read: its schema is not (or not yet)
/// usable. `None` for an ACTIVE workspace (a suspended entity still reads).
pub fn workspace_unavailable_reason(status: &str) -> Option<&'static str> {
    match status {
        "ACTIVE" => None,
        "PROVISIONING" => Some("workspace_provisioning"),
        "FAILED" => Some("workspace_failed"),
        _ => Some("workspace_unavailable"),
    }
}

/// The `GET /tenants/{id}/ai-usage` body for one workspace.
pub fn tenant_usage_json(
    tenant_id: Uuid,
    days: i64,
    usage: &TenantAiUsage,
    unavailable_reason: Option<&str>,
) -> JsonValue {
    json!({
        "tenant_id": tenant_id.to_string(),
        "range_days": days,
        "runs": usage.runs(),
        "tokens": usage.tokens(),
        "prompt_tokens": usage.prompt_tokens(),
        "completion_tokens": usage.completion_tokens(),
        "by_provider_model": usage_rows_json(&usage.chat),
        "eval": eval_json(&usage.eval),
        "available": unavailable_reason.is_none(),
        "unavailable_reason": unavailable_reason,
    })
}

/// One workspace's AI usage report over a `days`-day window starting at
/// `since`: 404 for an unknown workspace, zeros with `available: false` for a
/// workspace whose schema is provisioning or failed.
pub async fn tenant_ai_usage_report(
    registry: &DbRegistry,
    tenant_id: Uuid,
    days: i64,
    since: DateTime<Utc>,
) -> Result<JsonValue, AdminError> {
    let row = registry
        .catalog
        .query_one(sql::stmt(
            "SELECT status FROM global_catalog.tenants WHERE id = $1::uuid",
            vec![Value::from(tenant_id.to_string())],
        ))
        .await?
        .ok_or_else(|| AdminError::not_found("tenant not found"))?;
    let status: String = sql::get(&row, "status")?;
    let reason = workspace_unavailable_reason(&status);
    let usage = match reason {
        Some(_) => TenantAiUsage::default(),
        None => tenant_ai_usage(registry, tenant_id.to_string(), sql::ts_param(since)).await?,
    };
    Ok(tenant_usage_json(tenant_id, days, &usage, reason))
}

/// Parse the `ai-usage` path id and `days` query (1..=365, default 30).
pub fn parse_ai_usage_request(id: &str, days: Option<&str>) -> Result<(Uuid, i64), AdminError> {
    let tenant_id = sql::parse_uuid(id, "tenant id")?;
    let days = parse_days(days)?;
    Ok((tenant_id, days))
}

/// `GET /tenants/{id}/ai-usage?days=30`
pub async fn tenant_ai_usage_route(
    State(state): State<AppState>,
    _admin: AdminPrincipal,
    Path(id): Path<String>,
    AdminQuery(query): AdminQuery,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let (tenant_id, days) = parse_ai_usage_request(&id, query.get("days"))?;
    let since = window_start(Utc::now().date_naive(), days);
    Ok(Json(
        tenant_ai_usage_report(registry, tenant_id, days, since).await?,
    ))
}

/// `GET /metrics/overview?days=30`
pub async fn overview(
    State(state): State<AppState>,
    _admin: AdminPrincipal,
    AdminQuery(query): AdminQuery,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let days = parse_days(query.get("days"))?;
    let today = Utc::now().date_naive();
    let since = window_start(today, days);
    let since_param = sql::ts_param(since);
    let catalog = &registry.catalog;

    let tenants = catalog
        .query_one(sql::stmt(
            format!(
                "SELECT COUNT(*)::bigint AS total, \
                 COUNT(*) FILTER (WHERE {DERIVED_STATUS} = 'ACTIVE')::bigint AS active, \
                 COUNT(*) FILTER (WHERE e.status::text = 'SUSPENDED')::bigint AS suspended, \
                 COUNT(*) FILTER (WHERE t.created_at >= $1::timestamptz)::bigint AS new_in_range \
                 FROM global_catalog.tenants t \
                 LEFT JOIN global_catalog.legal_entity_directory e ON e.tenant_id = t.id"
            ),
            vec![Value::from(since_param.clone())],
        ))
        .await?
        .ok_or_else(|| AdminError::Internal("tenant counts returned no row".to_string()))?;
    let users = catalog
        .query_one(sql::stmt(
            "SELECT COUNT(*)::bigint AS total, \
             COUNT(*) FILTER (WHERE is_active)::bigint AS active, \
             COUNT(*) FILTER (WHERE created_at >= $1::timestamptz)::bigint AS new_in_range \
             FROM global_catalog.users",
            vec![Value::from(since_param.clone())],
        ))
        .await?
        .ok_or_else(|| AdminError::Internal("user counts returned no row".to_string()))?;

    let sub_rows = catalog
        .query_all(sql::stmt(
            "SELECT status, COUNT(*)::bigint AS n FROM global_catalog.tenant_subscriptions \
             GROUP BY status",
            vec![],
        ))
        .await?;
    let mut sub_counts: HashMap<String, i64> = HashMap::new();
    for row in &sub_rows {
        sub_counts.insert(sql::get(row, "status")?, sql::get(row, "n")?);
    }
    let sub_count = |status: &str| sub_counts.get(status).copied().unwrap_or(0);

    let mrr_rows = catalog
        .query_all(sql::stmt(
            "SELECT pp.currency::text AS currency, pp.billing_interval AS billing_interval, \
             SUM(pp.amount)::text AS total \
             FROM global_catalog.tenant_subscriptions s \
             JOIN global_catalog.plan_prices pp ON pp.id = s.price_id \
             WHERE s.status IN ('ACTIVE', 'PAST_DUE') \
             GROUP BY pp.currency, pp.billing_interval",
            vec![],
        ))
        .await?;
    let mut mrr_inputs = Vec::with_capacity(mrr_rows.len());
    for row in &mrr_rows {
        let total_text: String = sql::get(row, "total")?;
        let total = total_text
            .parse::<Decimal>()
            .map_err(|e| AdminError::Internal(format!("bad MRR total: {e}")))?;
        mrr_inputs.push((
            sql::get::<String>(row, "currency")?,
            sql::get::<String>(row, "billing_interval")?,
            total,
        ));
    }
    let mrr: Vec<JsonValue> = mrr_by_currency(&mrr_inputs)
        .into_iter()
        .map(|(currency, amount)| json!({ "currency": currency, "amount": render::format_money(&amount) }))
        .collect();

    let tenant_signups =
        signup_series(catalog, "global_catalog.tenants", since, days, today).await?;
    let user_signups = signup_series(catalog, "global_catalog.users", since, days, today).await?;
    let ai = ai_usage(registry, since).await;

    Ok(Json(json!({
        "range_days": days,
        "tenants": {
            "total": sql::get::<i64>(&tenants, "total")?,
            "active": sql::get::<i64>(&tenants, "active")?,
            "suspended": sql::get::<i64>(&tenants, "suspended")?,
            "new_in_range": sql::get::<i64>(&tenants, "new_in_range")?,
        },
        "users": {
            "total": sql::get::<i64>(&users, "total")?,
            "active": sql::get::<i64>(&users, "active")?,
            "new_in_range": sql::get::<i64>(&users, "new_in_range")?,
        },
        "subscriptions": {
            "trialing": sub_count("TRIALING"),
            "active": sub_count("ACTIVE"),
            "past_due": sub_count("PAST_DUE"),
            "canceled": sub_count("CANCELED"),
        },
        "mrr": mrr,
        "ai": {
            "runs": saturating_sum(ai.by_provider_model.iter().map(|row| row.runs)),
            "tokens": saturating_sum(ai.by_provider_model.iter().map(|row| row.tokens)),
            "by_model": by_model(&ai.by_provider_model).iter()
                .map(|(model, runs, tokens)| json!({ "model_id": model, "runs": runs, "tokens": tokens }))
                .collect::<Vec<_>>(),
            "by_provider_model": usage_rows_json(&ai.by_provider_model),
            "eval": eval_json(&ai.eval),
            "by_tenant": ai.by_tenant.iter().map(|rank| json!({
                "tenant_id": rank.tenant_id,
                "name": rank.name,
                "runs": rank.runs,
                "tokens": rank.tokens,
                "eval_runs": rank.eval_runs,
                "eval_tokens": rank.eval_tokens,
            })).collect::<Vec<_>>(),
            "by_tenant_scope": "sampled",
            "sampled_tenants": ai.sampled,
            "skipped_tenants": ai.skipped,
            "capped": ai.capped,
        },
        "series": {
            "tenant_signups": tenant_signups,
            "user_signups": user_signups,
        },
    })))
}

/// `table` is one of this module's two constant table names (never user input).
async fn signup_series<C: ConnectionTrait>(
    conn: &C,
    table: &'static str,
    since: DateTime<Utc>,
    days: i64,
    today: NaiveDate,
) -> Result<Vec<JsonValue>, AdminError> {
    let rows = conn
        .query_all(sql::stmt(
            format!(
                "SELECT to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD') AS day, \
                 COUNT(*)::bigint AS n FROM {table} \
                 WHERE created_at >= $1::timestamptz GROUP BY 1"
            ),
            vec![Value::from(sql::ts_param(since))],
        ))
        .await?;
    let mut counts = HashMap::new();
    for row in &rows {
        counts.insert(sql::get::<String>(row, "day")?, sql::get::<i64>(row, "n")?);
    }
    Ok(zero_fill(days, today, &counts))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::str::FromStr;

    fn dec(s: &str) -> Decimal {
        Decimal::from_str(s).unwrap()
    }

    fn row(currency: &str, interval: &str, total: &str) -> (String, String, Decimal) {
        (currency.to_string(), interval.to_string(), dec(total))
    }

    #[test]
    fn days_parameter_bounds() {
        assert_eq!(parse_days(None).unwrap(), 30);
        assert_eq!(parse_days(Some("1")).unwrap(), 1);
        assert_eq!(parse_days(Some("365")).unwrap(), 365);
        for bad in ["0", "366", "-1", "abc", "1.5"] {
            assert!(parse_days(Some(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn mrr_normalises_yearly_to_monthly_per_currency() {
        let rows = vec![
            row("INR", "MONTH", "499.0000"),
            row("INR", "YEAR", "6000.0000"),
            row("USD", "YEAR", "120.0000"),
            row("USD", "MONTH", "10.5000"),
        ];
        let out = mrr_by_currency(&rows);
        assert_eq!(render::format_money(&out["INR"]), "999.0000");
        assert_eq!(render::format_money(&out["USD"]), "20.5000");
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn mrr_divides_once_so_thirds_round_only_at_the_end() {
        // 3 x 100.00/yr = 300.00/yr = 25.00/mo; dividing each first would
        // accumulate 8.3333 x 3 = 24.9999.
        let rows = vec![row("INR", "YEAR", "300.0000")];
        let out = mrr_by_currency(&rows);
        assert_eq!(render::format_money(&out["INR"]), "25.0000");
        let odd = mrr_by_currency(&[row("EUR", "YEAR", "100.0000")]);
        assert_eq!(render::format_money(&odd["EUR"]), "8.3333");
    }

    #[test]
    fn mrr_is_empty_without_billable_subscriptions() {
        assert!(mrr_by_currency(&[]).is_empty());
    }

    #[test]
    fn series_is_zero_filled_ordered_and_inclusive_of_today() {
        let today = NaiveDate::from_ymd_opt(2026, 11, 14).unwrap();
        let counts = HashMap::from([
            ("2026-11-14".to_string(), 3),
            ("2026-11-12".to_string(), 1),
            ("2026-01-01".to_string(), 99),
        ]);
        let series = zero_fill(4, today, &counts);
        let dates: Vec<&str> = series.iter().map(|p| p["date"].as_str().unwrap()).collect();
        assert_eq!(
            dates,
            ["2026-11-11", "2026-11-12", "2026-11-13", "2026-11-14"]
        );
        let values: Vec<i64> = series
            .iter()
            .map(|p| p["count"].as_i64().unwrap())
            .collect();
        assert_eq!(values, [0, 1, 0, 3]);
        assert_eq!(zero_fill(1, today, &HashMap::new()).len(), 1);
    }

    #[test]
    fn window_starts_at_utc_midnight_of_the_first_day() {
        let today = NaiveDate::from_ymd_opt(2026, 11, 14).unwrap();
        assert_eq!(
            window_start(today, 30).to_rfc3339(),
            "2026-10-16T00:00:00+00:00"
        );
        assert_eq!(
            window_start(today, 1).to_rfc3339(),
            "2026-11-14T00:00:00+00:00"
        );
    }

    fn chat(provider: &str, model: &str, runs: i64, tokens: i64) -> UsageRow {
        UsageRow {
            provider_id: provider.to_string(),
            model_id: model.to_string(),
            runs,
            tokens,
            prompt_tokens: tokens / 2,
            completion_tokens: tokens - tokens / 2,
        }
    }

    fn eval(provider: &str, model: &str, runs: i64, tokens: i64) -> EvalUsageRow {
        EvalUsageRow {
            provider: provider.to_string(),
            model: model.to_string(),
            runs,
            tokens,
        }
    }

    fn sample(
        id: &str,
        chat_rows: Vec<UsageRow>,
        eval_rows: Vec<EvalUsageRow>,
    ) -> TenantUsageSample {
        TenantUsageSample {
            tenant_id: id.to_string(),
            name: format!("Workspace {id}"),
            usage: TenantAiUsage {
                chat: chat_rows,
                eval: eval_rows,
            },
        }
    }

    #[test]
    fn usage_merge_keeps_provider_model_pairs_distinct_and_sorts_by_runs() {
        let parts = vec![
            vec![chat("azure", "gpt-a", 2, 100), chat("mock", "gpt-b", 5, 10)],
            vec![chat("azure", "gpt-a", 4, 50), chat("openai", "gpt-a", 1, 7)],
        ];
        let merged = merge_usage(&parts);
        assert_eq!(
            merged,
            vec![
                UsageRow {
                    provider_id: "azure".into(),
                    model_id: "gpt-a".into(),
                    runs: 6,
                    tokens: 150,
                    prompt_tokens: 50 + 25,
                    completion_tokens: 50 + 25,
                },
                chat("mock", "gpt-b", 5, 10),
                chat("openai", "gpt-a", 1, 7),
            ]
        );
        assert!(merge_usage(&[]).is_empty());
    }

    #[test]
    fn by_model_keeps_its_shape_merged_across_providers() {
        let rows = merge_usage(&[vec![
            chat("azure", "gpt-a", 2, 100),
            chat("openai", "gpt-a", 4, 50),
            chat("mock", "gpt-b", 5, 10),
        ]]);
        assert_eq!(
            by_model(&rows),
            vec![("gpt-a".to_string(), 6, 150), ("gpt-b".to_string(), 5, 10)]
        );
        let body = tenant_usage_json(
            Uuid::nil(),
            30,
            &TenantAiUsage {
                chat: rows,
                eval: Vec::new(),
            },
            None,
        );
        assert_eq!(body["runs"], 11);
        assert_eq!(body["tokens"], 160);
        assert_eq!(body["by_provider_model"][0]["provider_id"], "mock");
    }

    #[test]
    fn eval_series_stays_separate_from_chat_totals() {
        let usage = TenantAiUsage {
            chat: vec![chat("azure", "gpt-a", 3, 300)],
            eval: merge_eval_usage(&[
                vec![eval("hosted", "gpt-a", 2, 1_000)],
                vec![eval("hosted", "gpt-a", 1, 500), eval("mock", "m", 1, 0)],
            ]),
        };
        let body = tenant_usage_json(Uuid::nil(), 7, &usage, None);
        assert_eq!(body["runs"], 3);
        assert_eq!(body["tokens"], 300);
        assert_eq!(body["prompt_tokens"], 150);
        assert_eq!(body["completion_tokens"], 150);
        assert_eq!(body["eval"]["runs"], 4);
        assert_eq!(body["eval"]["tokens"], 1_500);
        assert_eq!(
            body["eval"]["by_provider_model"][0],
            json!({"provider_id": "hosted", "model_id": "gpt-a", "runs": 3, "tokens": 1_500})
        );
        assert_eq!(body["available"], true);
        assert_eq!(body["unavailable_reason"], JsonValue::Null);
    }

    #[test]
    fn unavailable_workspace_reports_zeros_with_a_reason() {
        assert_eq!(workspace_unavailable_reason("ACTIVE"), None);
        assert_eq!(
            workspace_unavailable_reason("PROVISIONING"),
            Some("workspace_provisioning")
        );
        assert_eq!(
            workspace_unavailable_reason("FAILED"),
            Some("workspace_failed")
        );
        assert_eq!(
            workspace_unavailable_reason("ARCHIVED"),
            Some("workspace_unavailable")
        );
        let body = tenant_usage_json(
            Uuid::nil(),
            30,
            &TenantAiUsage::default(),
            Some("workspace_provisioning"),
        );
        assert_eq!(body["available"], false);
        assert_eq!(body["unavailable_reason"], "workspace_provisioning");
        assert_eq!(body["runs"], 0);
        assert_eq!(body["eval"]["runs"], 0);
        assert_eq!(body["by_provider_model"], json!([]));
    }

    #[test]
    fn top_tenants_orders_by_total_tokens_then_runs_then_id() {
        let samples = vec![
            sample("c", vec![chat("p", "m", 1, 100)], vec![]),
            // Same total tokens as "c" once eval spend counts, more runs.
            sample(
                "b",
                vec![chat("p", "m", 2, 40)],
                vec![eval("p", "m", 1, 60)],
            ),
            // Ties "b" on tokens and runs: the lower id wins.
            sample("a", vec![chat("p", "m", 3, 100)], vec![]),
            sample("d", vec![chat("p", "m", 9, 500)], vec![]),
            // No runs of either kind: not ranked.
            sample("e", vec![], vec![]),
        ];
        let ranked = top_tenants(&samples, TOP_TENANTS);
        let ids: Vec<&str> = ranked.iter().map(|r| r.tenant_id.as_str()).collect();
        assert_eq!(ids, ["d", "a", "b", "c"]);
        assert_eq!(ranked[2].eval_tokens, 60);
        assert_eq!(ranked[2].tokens, 40);
        assert_eq!(ranked[2].name, "Workspace b");
        assert_eq!(top_tenants(&samples, 2).len(), 2);
        // Eval-only spend is ranked too.
        let eval_only = top_tenants(&[sample("x", vec![], vec![eval("p", "m", 1, 9)])], 10);
        assert_eq!(eval_only.len(), 1);
        assert_eq!(eval_only[0].eval_runs, 1);
    }

    #[test]
    fn request_parsing_rejects_a_bad_id_and_days_out_of_range() {
        let id = "3f2b8c1e-5a47-4d0e-9b6a-1c2d3e4f5a6b";
        assert_eq!(
            parse_ai_usage_request(id, None).unwrap(),
            (Uuid::parse_str(id).unwrap(), 30)
        );
        assert_eq!(parse_ai_usage_request(id, Some("365")).unwrap().1, 365);
        for (raw_id, days) in [
            ("not-a-uuid", None),
            (id, Some("0")),
            (id, Some("366")),
            (id, Some("seven")),
        ] {
            let error = parse_ai_usage_request(raw_id, days).unwrap_err();
            assert!(matches!(error, AdminError::Invalid(_)), "{raw_id} {days:?}");
        }
    }

    #[tokio::test]
    async fn ai_usage_route_refuses_a_caller_without_an_admin_token() {
        use tower::ServiceExt;
        let uri = "/api/v2/admin/tenants/3f2b8c1e-5a47-4d0e-9b6a-1c2d3e4f5a6b/ai-usage?days=7";
        let response = crate::app_router()
            .oneshot(
                axum::http::Request::builder()
                    .uri(uri)
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), axum::http::StatusCode::UNAUTHORIZED);
        let body = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        let body: JsonValue = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["error"]["code"], "UNAUTHENTICATED");
    }

    #[test]
    fn unavailable_maps_to_503_dependency_unavailable() {
        use axum::response::IntoResponse;
        let response =
            AdminError::Unavailable("the workspace database did not answer in time".into())
                .into_response();
        assert_eq!(
            response.status(),
            axum::http::StatusCode::SERVICE_UNAVAILABLE
        );
    }

    fn usage_row_strategy() -> impl Strategy<Value = UsageRow> {
        (
            prop::sample::select(vec!["azure", "mock", "none", "override", "unknown"]),
            prop::sample::select(vec!["gpt-a", "gpt-b", "m", "unknown"]),
            0i64..10_000,
            0i64..1_000_000_000,
            0i64..1_000_000_000,
        )
            .prop_map(|(provider, model, runs, prompt, completion)| UsageRow {
                provider_id: provider.to_string(),
                model_id: model.to_string(),
                runs,
                tokens: prompt + completion,
                prompt_tokens: prompt,
                completion_tokens: completion,
            })
    }

    fn eval_row_strategy() -> impl Strategy<Value = EvalUsageRow> {
        (
            prop::sample::select(vec!["hosted", "mock", "azure_openai"]),
            prop::sample::select(vec!["gpt-a", "m"]),
            0i64..10_000,
            0i64..1_000_000_000,
        )
            .prop_map(|(provider, model, runs, tokens)| EvalUsageRow {
                provider: provider.to_string(),
                model: model.to_string(),
                runs,
                tokens,
            })
    }

    type Tenants = Vec<(Vec<UsageRow>, Vec<EvalUsageRow>)>;

    fn tenants_strategy() -> impl Strategy<Value = Tenants> {
        prop::collection::vec(
            (
                prop::collection::vec(usage_row_strategy(), 0..6),
                prop::collection::vec(eval_row_strategy(), 0..4),
            ),
            0..8,
        )
    }

    fn chat_key_sums(rows: &[UsageRow]) -> BTreeMap<(String, String), [i64; 4]> {
        let mut sums = BTreeMap::new();
        for row in rows {
            let entry = sums
                .entry((row.provider_id.clone(), row.model_id.clone()))
                .or_insert([0i64; 4]);
            entry[0] += row.runs;
            entry[1] += row.tokens;
            entry[2] += row.prompt_tokens;
            entry[3] += row.completion_tokens;
        }
        sums
    }

    // Property 14: rollup merge. Merging per-workspace usage (chat and eval,
    // each keyed by provider and model) gives, for every key, exactly the sum
    // of the parts; the result does not depend on the order of workspaces or
    // of rows, nor on how rows are split between workspaces; every key appears
    // once; the back-compatible `by_model` totals equal the `by_provider_model`
    // totals; and the top-workspaces ranking is order-independent.
    // Validates: Requirements 5.1
    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        #[test]
        fn rollup_merge_is_an_order_independent_sum_with_unique_keys(
            (tenants, shuffled_chat, shuffled_eval, shuffled_tenants) in tenants_strategy()
                .prop_flat_map(|tenants| {
                    let chat: Vec<UsageRow> =
                        tenants.iter().flat_map(|(c, _)| c.clone()).collect();
                    let eval: Vec<EvalUsageRow> =
                        tenants.iter().flat_map(|(_, e)| e.clone()).collect();
                    let order: Vec<usize> = (0..tenants.len()).collect();
                    (
                        Just(tenants),
                        Just(chat).prop_shuffle(),
                        Just(eval).prop_shuffle(),
                        Just(order).prop_shuffle(),
                    )
                }),
        ) {
            let chat_parts: Vec<Vec<UsageRow>> =
                tenants.iter().map(|(c, _)| c.clone()).collect();
            let eval_parts: Vec<Vec<EvalUsageRow>> =
                tenants.iter().map(|(_, e)| e.clone()).collect();
            let merged = merge_usage(&chat_parts);
            let merged_eval = merge_eval_usage(&eval_parts);

            // Merged sums equal the sums of the parts, per key.
            let flat: Vec<UsageRow> = chat_parts.iter().flatten().cloned().collect();
            let expected = chat_key_sums(&flat);
            prop_assert_eq!(merged.len(), expected.len());
            for row in &merged {
                let sums = expected[&(row.provider_id.clone(), row.model_id.clone())];
                prop_assert_eq!(
                    [row.runs, row.tokens, row.prompt_tokens, row.completion_tokens],
                    sums
                );
            }
            let eval_total: i64 = eval_parts.iter().flatten().map(|r| r.tokens).sum();
            prop_assert_eq!(merged_eval.iter().map(|r| r.tokens).sum::<i64>(), eval_total);
            let eval_runs: i64 = eval_parts.iter().flatten().map(|r| r.runs).sum();
            prop_assert_eq!(merged_eval.iter().map(|r| r.runs).sum::<i64>(), eval_runs);

            // Keys are unique.
            let keys: std::collections::BTreeSet<(&str, &str)> = merged
                .iter()
                .map(|r| (r.provider_id.as_str(), r.model_id.as_str()))
                .collect();
            prop_assert_eq!(keys.len(), merged.len());
            let eval_keys: std::collections::BTreeSet<(&str, &str)> = merged_eval
                .iter()
                .map(|r| (r.provider.as_str(), r.model.as_str()))
                .collect();
            prop_assert_eq!(eval_keys.len(), merged_eval.len());

            // Order and partition independence: every row in a shuffled order,
            // each as its own part.
            let regrouped: Vec<Vec<UsageRow>> =
                shuffled_chat.iter().map(|r| vec![r.clone()]).collect();
            prop_assert_eq!(&merge_usage(&regrouped), &merged);
            let regrouped_eval: Vec<Vec<EvalUsageRow>> =
                shuffled_eval.iter().map(|r| vec![r.clone()]).collect();
            prop_assert_eq!(&merge_eval_usage(&regrouped_eval), &merged_eval);

            // by_model (merged across providers) agrees with by_provider_model.
            let models = by_model(&merged);
            prop_assert_eq!(
                models.iter().map(|m| m.1).sum::<i64>(),
                merged.iter().map(|r| r.runs).sum::<i64>()
            );
            prop_assert_eq!(
                models.iter().map(|m| m.2).sum::<i64>(),
                merged.iter().map(|r| r.tokens).sum::<i64>()
            );
            for (model, runs, tokens) in &models {
                let matching = merged.iter().filter(|r| &r.model_id == model);
                let (r, t) = matching.fold((0, 0), |(r, t), row| (r + row.runs, t + row.tokens));
                prop_assert_eq!((*runs, *tokens), (r, t));
            }

            // The top-workspaces ranking ignores the sampling order.
            let samples: Vec<TenantUsageSample> = tenants
                .iter()
                .enumerate()
                .map(|(i, (c, e))| sample(&format!("t{i:02}"), c.clone(), e.clone()))
                .collect();
            let permuted: Vec<TenantUsageSample> =
                shuffled_tenants.iter().map(|&i| samples[i].clone()).collect();
            prop_assert_eq!(
                top_tenants(&samples, TOP_TENANTS),
                top_tenants(&permuted, TOP_TENANTS)
            );
        }
    }
}
