//! `GET /health` for operators: the state of each part of the platform. Always
//! 200 with the bad parts named; a 503 would tell the operator nothing.
//!
//! Read when asked, with short limits, so nothing here can be stale. Details are
//! counts, ages and fixed words: never a secret, an address, or anything of a
//! workspace.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::{extract::State, Json};
use chrono::{DateTime, Utc};
use futures::StreamExt;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value as JsonValue};

use super::{
    auth::AdminPrincipal, crypto::SecretBox, error::AdminError, net, registry, settings, sql,
};
use crate::{
    auth::TenantContext,
    copilot::lm,
    db::{self, DbRegistry},
    errors::PersistenceError,
    finance::jobs::host,
    AppState,
};

const PART_LIMIT: Duration = Duration::from_secs(3);
/// Every workspace is asked at the same time in groups; all of it stops here.
const WORKSPACES_LIMIT: Duration = Duration::from_secs(8);
const WORKSPACE_SAMPLE: i64 = 100;
const WORKSPACE_CONCURRENCY: usize = 8;
/// A worker that has not reported for this long is not running.
const BEAT_MAX_AGE_MS: u64 = 180_000;
/// A due job older than this means the queue is behind.
const QUEUE_LATE_SECS: i64 = 900;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Health {
    Ok,
    Degraded,
    Down,
    Unknown,
}

impl Health {
    fn as_str(self) -> &'static str {
        match self {
            Health::Ok => "ok",
            Health::Degraded => "degraded",
            Health::Down => "down",
            Health::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub name: &'static str,
    pub state: Health,
    pub detail: String,
}

fn part(name: &'static str, state: Health, detail: impl Into<String>) -> Part {
    Part {
        name,
        state,
        detail: detail.into(),
    }
}

/// What one workspace's database answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sample {
    pub worker_ready: bool,
    /// Jobs that are due and not taken.
    pub waiting: i64,
    pub oldest_wait_secs: i64,
}

/// `good` of `total`: all is ok, none is down, some is degraded.
fn share(good: usize, total: usize) -> Health {
    match good {
        _ if good == total => Health::Ok,
        0 => Health::Down,
        _ => Health::Degraded,
    }
}

/// The three parts that live in the workspaces' own databases, from what each
/// sampled workspace answered (`None`: it did not, in time).
pub fn workspace_parts(samples: &[Option<Sample>]) -> [Part; 3] {
    let total = samples.len();
    let answered: Vec<Sample> = samples.iter().flatten().copied().collect();
    let databases = part(
        "workspace_databases",
        share(answered.len(), total),
        format!("{} of {total} workspaces answered", answered.len()),
    );
    if answered.is_empty() {
        let why = if total == 0 {
            "there are no workspaces yet"
        } else {
            "no workspace database answered"
        };
        return [
            databases,
            part("worker", Health::Unknown, why),
            part("job_queue", Health::Unknown, why),
        ];
    }
    let served = answered.iter().filter(|s| s.worker_ready).count();
    let waiting: i64 = answered.iter().map(|s| s.waiting).sum();
    let oldest = answered
        .iter()
        .map(|s| s.oldest_wait_secs)
        .max()
        .unwrap_or(0);
    [
        databases,
        part(
            "worker",
            share(served, answered.len()),
            format!(
                "a worker reported in the last 3 minutes for {served} of {} workspaces",
                answered.len()
            ),
        ),
        part(
            "job_queue",
            if waiting > 0 && oldest > QUEUE_LATE_SECS {
                Health::Degraded
            } else {
                Health::Ok
            },
            if waiting == 0 {
                "nothing is waiting".to_string()
            } else {
                format!("{waiting} waiting, the oldest for {oldest} seconds")
            },
        ),
    ]
}

async fn catalog_database(registry: &DbRegistry) -> Part {
    let started = Instant::now();
    let asked = registry
        .catalog
        .query_one(sql::stmt("SELECT 1 AS one", vec![]));
    match tokio::time::timeout(PART_LIMIT, asked).await {
        Ok(Ok(_)) => part(
            "catalog_database",
            Health::Ok,
            format!("answered in {} ms", started.elapsed().as_millis()),
        ),
        Ok(Err(_)) => part("catalog_database", Health::Down, "refused the query"),
        Err(_) => part("catalog_database", Health::Down, "did not answer in time"),
    }
}

async fn read_sample(tx: &DatabaseTransaction) -> Result<Sample, PersistenceError> {
    tx.execute_unprepared("SET TRANSACTION READ ONLY")
        .await
        .map_err(db::routing::db_err)?;
    let worker_ready = host::readiness(tx, host::WORKER_SCHEMA_EPOCH, BEAT_MAX_AGE_MS)
        .await
        .is_ok_and(|verdict| verdict.ready);
    let row = tx
        .query_one(sql::stmt(
            "SELECT COUNT(*)::bigint AS waiting, \
             COALESCE(EXTRACT(EPOCH FROM (NOW() - MIN(due_at))), 0)::bigint AS oldest \
             FROM jobs WHERE state = 'QUEUED' AND due_at <= NOW()",
            vec![],
        ))
        .await
        .map_err(db::routing::db_err)?;
    let read = |column: &str| match &row {
        Some(row) => row.try_get::<i64>("", column).map_err(db::routing::db_err),
        None => Ok(0),
    };
    Ok(Sample {
        worker_ready,
        waiting: read("waiting")?,
        oldest_wait_secs: read("oldest")?,
    })
}

async fn sample(registry: &DbRegistry, tenant_id: String) -> Option<Sample> {
    let ctx = TenantContext {
        user_id: "platform-admin".to_string(),
        tenant_id,
        schema_name: String::new(),
        scopes: Vec::new(),
    };
    let work = async {
        let target = db::routing::resolve_target(registry, &ctx).await?;
        db::with_tenant_connection::<Sample, PersistenceError, _>(registry, target, move |tx| {
            Box::pin(read_sample(tx))
        })
        .await
    };
    tokio::time::timeout(PART_LIMIT, work).await.ok()?.ok()
}

async fn workspaces(registry: &DbRegistry) -> Vec<Part> {
    let ids = registry.catalog.query_all(sql::stmt(
        format!(
            "SELECT id::text AS id FROM global_catalog.tenants WHERE status = 'ACTIVE' \
             ORDER BY created_at DESC, id DESC LIMIT {WORKSPACE_SAMPLE}"
        ),
        vec![],
    ));
    let ids: Option<Vec<String>> = match tokio::time::timeout(PART_LIMIT, ids).await {
        Ok(Ok(rows)) => rows
            .iter()
            .map(|row| row.try_get::<String>("", "id").ok())
            .collect(),
        _ => None,
    };
    let Some(ids) = ids else {
        return ["workspace_databases", "worker", "job_queue"]
            .map(|name| part(name, Health::Unknown, "the workspaces could not be listed"))
            .to_vec();
    };
    let total = ids.len();
    let mut asked = futures::stream::iter(ids)
        .map(|id| sample(registry, id))
        .buffer_unordered(WORKSPACE_CONCURRENCY);
    let mut samples = Vec::with_capacity(total);
    let deadline = tokio::time::Instant::now() + WORKSPACES_LIMIT;
    while let Ok(Some(answer)) = tokio::time::timeout_at(deadline, asked.next()).await {
        samples.push(answer);
    }
    // Whoever was not reached before the limit did not answer.
    samples.resize(total, None);
    workspace_parts(&samples).to_vec()
}

/// Whether a model is set up and bound here. The vendor is not called: that
/// costs money, and `POST /ai/providers/{id}/test` does it on request.
fn ai_provider() -> Part {
    let name = "ai_provider";
    match (lm::effective_lm_settings(), lm::lm_bound()) {
        (Ok(settings), true) if settings.provider == lm::PROVIDER_MOCK => {
            part(name, Health::Degraded, "the demo model is in use")
        }
        (Ok(_), true) => part(
            name,
            Health::Ok,
            "a model is set up; the vendor was not called",
        ),
        (Ok(_), false) => part(
            name,
            Health::Down,
            "the configured model could not be loaded",
        ),
        (Err(_), _) => part(name, Health::Down, "no model is set up"),
    }
}

fn secrets_key() -> Part {
    match SecretBox::from_env() {
        Ok(_) => part("secrets_key", Health::Ok, "set"),
        Err(super::crypto::SecretsError::NotConfigured) => part(
            "secrets_key",
            Health::Down,
            "not set: no key or token can be stored or read",
        ),
        Err(_) => part("secrets_key", Health::Down, "set, but not usable"),
    }
}

/// Whether the billing service answers at all; what it answers does not matter.
async fn billing_service(registry: &DbRegistry) -> Part {
    let name = "billing_service";
    let address = match settings::load(registry, settings::BILLING_SERVICE).await {
        Ok(Some(setting)) if setting.unreadable => {
            return part(name, Health::Down, "its stored token cannot be read")
        }
        Ok(Some(setting)) => setting
            .value
            .get("url")
            .and_then(JsonValue::as_str)
            .map(str::to_string),
        Ok(None) => std::env::var("BILLING_SERVICE_URL").ok(),
        Err(_) => return part(name, Health::Unknown, "its settings could not be read"),
    };
    let Some(address) = address.filter(|url| !url.trim().is_empty()) else {
        return part(name, Health::Unknown, "not set up");
    };
    let asked = async {
        let url = reqwest::Url::parse(address.trim()).ok()?;
        let target = net::resolve_target(&url).await.ok()?;
        match net::get(&target, &[]).await {
            // It answered; the root need not be a page.
            Ok(_) | Err(net::NetError::Redirect | net::NetError::TooLarge) => Some(()),
            Err(_) => None,
        }
    };
    match tokio::time::timeout(PART_LIMIT, asked).await {
        Ok(Some(())) => part(name, Health::Ok, "it answers"),
        _ => part(name, Health::Down, "it does not answer"),
    }
}

/// Whether AI calls are being recorded, and why not when they are not.
async fn ai_record_keeping(registry: &DbRegistry) -> Part {
    use crate::ai_records::{choice, key_state, policy, KeyState, Mode, Policy};
    let name = "ai_records";
    let (mode, key) = (choice(registry).await.mode, key_state());
    match policy(mode, key) {
        Policy::Must => part(name, Health::Ok, "every AI call is recorded"),
        Policy::Try => part(
            name,
            Health::Degraded,
            "AI calls are recorded when possible, and go on when not",
        ),
        Policy::Skip if mode == Some(Mode::Off) => {
            part(name, Health::Degraded, "recording is turned off")
        }
        Policy::Skip => part(
            name,
            Health::Down,
            "AI calls are not recorded: no key was ever set up",
        ),
        Policy::Refuse if key == KeyState::Missing => part(
            name,
            Health::Down,
            "AI calls are refused: recording is required and no key is set up",
        ),
        Policy::Refuse => part(
            name,
            Health::Down,
            "AI calls are refused: the key is set, but not usable",
        ),
    }
}

/// When this process first saw each part in the state it is in.
fn since(name: &'static str, state: Health, now: DateTime<Utc>) -> DateTime<Utc> {
    type Seen = HashMap<&'static str, (Health, DateTime<Utc>)>;
    static SEEN: OnceLock<Mutex<Seen>> = OnceLock::new();
    let Ok(mut seen) = SEEN.get_or_init(Default::default).lock() else {
        return now;
    };
    let entry = seen.entry(name).or_insert((state, now));
    if entry.0 != state {
        *entry = (state, now);
    }
    entry.1
}

/// `GET /health`
pub async fn read(
    State(state): State<AppState>,
    _admin: AdminPrincipal,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let (catalog, workspaces, billing, records) = tokio::join!(
        catalog_database(registry),
        workspaces(registry),
        billing_service(registry),
        ai_record_keeping(registry)
    );
    let now = Utc::now();
    let mut parts = vec![catalog];
    parts.extend(workspaces);
    parts.extend([ai_provider(), records, secrets_key(), billing]);
    let components: Vec<JsonValue> = parts
        .iter()
        .map(|part| {
            json!({
                "name": part.name,
                "state": part.state.as_str(),
                "detail": part.detail,
                "since": crate::render::format_utc_isoformat(since(part.name, part.state, now)),
            })
        })
        .collect();
    Ok(Json(json!({
        "checked_at": crate::render::format_utc_isoformat(now),
        "components": components,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

        /// Property 12: a health state is `ok` only when every sampled workspace
        /// answered, `down` only when none did, and `degraded` otherwise; no
        /// detail holds a workspace name or id.
        /// Validates: Requirements 11.1, 11.2, 11.3
        #[test]
        fn property_12_health_follows_the_answers(
            answers in prop::collection::vec(
                prop::option::of((any::<bool>(), 0_i64..50, 0_i64..5_000)), 0..20),
        ) {
            let samples: Vec<Option<Sample>> = answers
                .iter()
                .map(|answer| answer.map(|(worker_ready, waiting, oldest)| Sample {
                    worker_ready,
                    waiting,
                    oldest_wait_secs: if waiting == 0 { 0 } else { oldest },
                }))
                .collect();
            let [databases, worker, queue] = workspace_parts(&samples);
            let answered = samples.iter().flatten().count();
            let expected = |good: usize, total: usize| {
                if good == total { Health::Ok } else if good == 0 { Health::Down } else { Health::Degraded }
            };
            prop_assert_eq!(databases.state, expected(answered, samples.len()));
            if answered == 0 {
                prop_assert_eq!(worker.state, Health::Unknown);
                prop_assert_eq!(queue.state, Health::Unknown);
            } else {
                let served = samples.iter().flatten().filter(|s| s.worker_ready).count();
                prop_assert_eq!(worker.state, expected(served, answered));
                let late = samples.iter().flatten().any(|s| s.oldest_wait_secs > QUEUE_LATE_SECS);
                prop_assert_eq!(queue.state, if late { Health::Degraded } else { Health::Ok });
            }
            // Counts and fixed words only: the parts are built without a name or
            // an id to put in.
            for part in [&databases, &worker, &queue] {
                prop_assert!(part.detail.len() < 100);
                prop_assert!(part.detail.chars().all(|c| c.is_ascii_alphanumeric() || " ,;".contains(c)));
            }
        }
    }

    #[test]
    fn a_state_keeps_its_first_time_until_it_changes() {
        let at = |secs: i64| DateTime::from_timestamp(1_800_000_000 + secs, 0).unwrap();
        assert_eq!(since("test-part", Health::Ok, at(0)), at(0));
        assert_eq!(since("test-part", Health::Ok, at(5)), at(0));
        assert_eq!(since("test-part", Health::Down, at(9)), at(9));
        assert_eq!(since("test-part", Health::Down, at(12)), at(9));
    }
}
