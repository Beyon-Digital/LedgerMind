//! Content checks and the operators' queue.
//!
//! A check asks an OpenAI-compatible `/moderations` endpoint (the AI provider
//! row the settings name) for a score per category, and compares each with the
//! threshold an operator set. It is off until an operator turns it on: it sends
//! the text to that provider. An item in the queue names its record and holds
//! categories and scores, never any text.

use std::collections::BTreeMap;
use std::str::FromStr;
use std::time::Duration;

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, Value as SqlValue};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::admin::error::AdminError;
use crate::admin::providers::{self, Upstream};
use crate::admin::{settings, sql};
use crate::db::DbRegistry;

pub const PROMPT: &str = "prompt";
pub const ANSWER: &str = "answer";
/// The AI provider row asked when the settings name none.
pub const DEFAULT_PROVIDER: &str = "moderation";
const CHECK_TIMEOUT: Duration = Duration::from_secs(10);
/// The most text one piece holds; longer text is checked in pieces.
const PIECE_CHARS: usize = 8_000;
/// Pieces one request to the provider holds.
const BATCH_PIECES: usize = 16;
/// The most pieces one check reads: more than the largest relayed request.
const MAX_PIECES: usize = 160;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Direction {
    #[default]
    Off,
    Flag,
    Block,
}

impl Direction {
    pub fn parse(raw: &str) -> Option<Direction> {
        match raw {
            "off" => Some(Direction::Off),
            "flag" => Some(Direction::Flag),
            "block" => Some(Direction::Block),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Direction::Off => "off",
            Direction::Flag => "flag",
            Direction::Block => "block",
        }
    }
}

/// The content-check settings in force.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checks {
    pub prompt: Direction,
    pub answer: Direction,
    /// Category to the score at which it counts, 0 to 1.
    pub thresholds: BTreeMap<String, Decimal>,
    pub provider_code: String,
}

impl Default for Checks {
    fn default() -> Self {
        Checks {
            prompt: Direction::Off,
            answer: Direction::Off,
            thresholds: BTreeMap::new(),
            provider_code: DEFAULT_PROVIDER.to_string(),
        }
    }
}

/// A threshold: a plain decimal from 0 to 1.
pub fn parse_threshold(raw: &str) -> Option<Decimal> {
    let text = raw.trim();
    let plain = !text.is_empty()
        && text.len() <= 12
        && text.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    plain
        .then(|| Decimal::from_str(text).ok())
        .flatten()
        .filter(|value| *value >= Decimal::ZERO && *value <= Decimal::ONE)
}

impl Checks {
    /// Read stored settings. Anything unusable reads as its default, which the
    /// admin API never stores.
    pub fn from_value(stored: Option<&Value>) -> Checks {
        let mut checks = Checks::default();
        let Some(stored) = stored else {
            return checks;
        };
        let direction = |field: &str| {
            stored
                .get(field)
                .and_then(Value::as_str)
                .and_then(Direction::parse)
                .unwrap_or_default()
        };
        checks.prompt = direction("prompt_mode");
        checks.answer = direction("answer_mode");
        if let Some(code) = stored.get("provider_code").and_then(Value::as_str) {
            checks.provider_code = code.to_string();
        }
        if let Some(thresholds) = stored.get("thresholds").and_then(Value::as_object) {
            checks.thresholds = thresholds
                .iter()
                .filter_map(|(name, raw)| Some((name.clone(), parse_threshold(raw.as_str()?)?)))
                .collect();
        }
        checks
    }

    pub fn json(&self) -> Value {
        let thresholds: serde_json::Map<String, Value> = self
            .thresholds
            .iter()
            .map(|(name, value)| (name.clone(), json!(value.normalize().to_string())))
            .collect();
        json!({
            "prompt_mode": self.prompt.as_str(),
            "answer_mode": self.answer.as_str(),
            "thresholds": thresholds,
            "provider_code": self.provider_code,
        })
    }

    /// The settings now: the database, else what this process last read.
    pub async fn load(registry: &DbRegistry) -> Checks {
        match settings::load(registry, settings::MODERATION).await {
            Ok(stored) => Checks::from_value(stored.as_ref().map(|setting| &setting.value)),
            Err(_) => {
                let held = settings::cached(settings::MODERATION);
                Checks::from_value(held.as_ref().map(|setting| &setting.value))
            }
        }
    }

    /// Check `text`, and queue an item when something counts. `Ok(true)` means
    /// it was flagged.
    pub async fn run(
        &self,
        registry: &DbRegistry,
        subject: &Subject,
        text: &str,
    ) -> Result<bool, CheckError> {
        let scores = self.scores(registry, text).await?;
        let over = over(&scores, &self.thresholds);
        if over.is_empty() {
            return Ok(false);
        }
        queue(registry, subject, "auto", &over, None).await?;
        Ok(true)
    }

    async fn scores(
        &self,
        registry: &DbRegistry,
        text: &str,
    ) -> Result<BTreeMap<String, Decimal>, CheckError> {
        let upstream = providers::relay_upstream(registry, &self.provider_code)
            .await
            .map_err(|_| CheckError::NotSetUp)?;
        let Upstream::Row {
            base_url,
            api_key,
            model,
            ..
        } = upstream
        else {
            return Err(CheckError::NotSetUp);
        };
        let chars: Vec<char> = text.chars().collect();
        let pieces: Vec<String> = chars
            .chunks(PIECE_CHARS)
            .map(|piece| piece.iter().collect())
            .collect();
        if pieces.len() > MAX_PIECES {
            return Err(CheckError::TooLong);
        }
        let client = reqwest::Client::new();
        let ask = |batch: &[String]| {
            let mut body = json!({ "input": batch });
            if let Some(model) = &model {
                body["model"] = json!(model);
            }
            let asked = client
                .post(format!("{base_url}/moderations"))
                .bearer_auth(api_key.expose())
                .timeout(CHECK_TIMEOUT)
                .json(&body)
                .send();
            let count = batch.len();
            async move {
                let answer: Value = asked
                    .await
                    .and_then(reqwest::Response::error_for_status)
                    // The error names the address only, never the text.
                    .map_err(|error| CheckError::Provider(error.without_url().to_string()))?
                    .json()
                    .await
                    .map_err(|_| CheckError::Provider("the answer is not JSON".to_string()))?;
                read_scores(&answer, count)
                    .ok_or_else(|| CheckError::Provider("the answer has no scores".to_string()))
            }
        };
        let answers = futures::future::try_join_all(pieces.chunks(BATCH_PIECES).map(ask)).await?;
        let mut highest: BTreeMap<String, Decimal> = BTreeMap::new();
        for (name, score) in answers.into_iter().flatten() {
            let held = highest.entry(name).or_insert(score);
            *held = (*held).max(score);
        }
        Ok(highest)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum CheckError {
    #[error("no usable provider is set up for content checks")]
    NotSetUp,
    #[error("the text is too long to check")]
    TooLong,
    #[error("the content check failed: {0}")]
    Provider(String),
    #[error("database error: {0}")]
    Db(#[from] sea_orm::DbErr),
}

/// A JSON number as an exact decimal; vendors write small scores as `1.2e-05`.
fn score_of(value: &Value) -> Option<Decimal> {
    let text = match value {
        Value::Number(number) => number.to_string(),
        Value::String(text) => text.clone(),
        _ => return None,
    };
    let score = Decimal::from_str(&text)
        .or_else(|_| Decimal::from_scientific_lossy(&text))
        .ok()?;
    Some(score.clamp(Decimal::ZERO, Decimal::ONE).round_dp(6))
}

/// The highest score of each category over every piece. `None` unless there is
/// one result per piece, so a piece nobody scored is never taken for clean.
pub fn read_scores(answer: &Value, pieces: usize) -> Option<BTreeMap<String, Decimal>> {
    let results = answer.get("results")?.as_array()?;
    if results.len() != pieces {
        return None;
    }
    let mut highest: BTreeMap<String, Decimal> = BTreeMap::new();
    for result in results {
        for (name, value) in result.get("category_scores")?.as_object()? {
            let score = score_of(value)?;
            let held = highest.entry(name.clone()).or_insert(score);
            *held = (*held).max(score);
        }
    }
    Some(highest)
}

/// The categories that count: those with a threshold and a score at or above
/// it, the highest score first.
pub fn over(
    scores: &BTreeMap<String, Decimal>,
    thresholds: &BTreeMap<String, Decimal>,
) -> Vec<(String, Decimal)> {
    let mut over: Vec<(String, Decimal)> = scores
        .iter()
        .filter(|(name, score)| thresholds.get(*name).is_some_and(|limit| *score >= limit))
        .map(|(name, score)| (name.clone(), *score))
        .collect();
    over.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    over
}

/// What an item is about.
#[derive(Debug, Clone)]
pub struct Subject {
    pub surface: &'static str,
    pub tenant_id: Option<Uuid>,
    pub user_id: Option<Uuid>,
    pub record_id: Option<Uuid>,
}

/// Put an item in the operators' queue. It holds no text.
pub async fn queue(
    registry: &DbRegistry,
    subject: &Subject,
    source: &'static str,
    categories: &[(String, Decimal)],
    report_reason: Option<&str>,
) -> Result<Uuid, sea_orm::DbErr> {
    let id = Uuid::new_v4();
    let categories: Vec<Value> = categories
        .iter()
        .map(|(name, score)| json!({ "name": name, "score": score.normalize().to_string() }))
        .collect();
    let text = |id: Option<Uuid>| SqlValue::from(id.map(|id| id.to_string()));
    registry
        .catalog
        .execute(sql::stmt(
            "INSERT INTO global_catalog.moderation_items \
             (id, source, surface, categories, tenant_id, user_id, record_id, report_reason) \
             VALUES ($1::uuid, $2, $3, $4::jsonb, $5::uuid, $6::uuid, $7::uuid, $8)",
            vec![
                SqlValue::from(id.to_string()),
                SqlValue::from(source.to_string()),
                SqlValue::from(subject.surface.to_string()),
                SqlValue::from(Value::Array(categories).to_string()),
                text(subject.tenant_id),
                text(subject.user_id),
                text(subject.record_id),
                SqlValue::from(report_reason.map(str::to_string)),
            ],
        ))
        .await?;
    Ok(id)
}

/// Whether an operator stopped this person from using AI.
pub async fn is_blocked(registry: &DbRegistry, person: Uuid) -> Result<bool, sea_orm::DbErr> {
    let row = registry
        .catalog
        .query_one(sql::stmt(
            "SELECT 1 AS one FROM global_catalog.ai_blocks WHERE user_id = $1::uuid",
            vec![SqlValue::from(person.to_string())],
        ))
        .await?;
    Ok(row.is_some())
}

/// Check settings an operator sends, whole. The canonical value to store.
pub fn accept(
    prompt_mode: &str,
    answer_mode: &str,
    thresholds: &BTreeMap<String, String>,
    provider_code: Option<&str>,
) -> Result<Checks, AdminError> {
    let direction = |field: &str, raw: &str| {
        Direction::parse(raw.trim())
            .ok_or_else(|| AdminError::invalid(format!("{field} must be off, flag or block")))
    };
    let mut checks = Checks {
        prompt: direction("prompt_mode", prompt_mode)?,
        answer: direction("answer_mode", answer_mode)?,
        ..Checks::default()
    };
    if let Some(code) = provider_code {
        checks.provider_code = crate::admin::validate::require_code(code)?;
    }
    if thresholds.len() > 50 {
        return Err(AdminError::invalid("at most 50 thresholds"));
    }
    for (name, raw) in thresholds {
        let usable =
            !name.trim().is_empty() && name.len() <= 80 && !name.chars().any(char::is_control);
        if !usable {
            return Err(AdminError::invalid("a threshold needs a category name"));
        }
        let value = parse_threshold(raw).ok_or_else(|| {
            AdminError::invalid(format!(
                "the threshold for {name} must be a decimal from \"0\" to \"1\""
            ))
        })?;
        checks.thresholds.insert(name.clone(), value);
    }
    let on = checks.prompt != Direction::Off || checks.answer != Direction::Off;
    if on && checks.thresholds.is_empty() {
        return Err(AdminError::invalid(
            "a check needs at least one threshold; without one nothing would ever count",
        ));
    }
    Ok(checks)
}
