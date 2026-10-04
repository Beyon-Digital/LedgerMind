//! Shared fixture glue for the A03 enterprise copilot lane tests
//! (`finance_agent_enterprise.rs`).
//!
//! The fixture is the A02 one — `#[path]`-included so the same real
//! domain state (catalog, tenant, chart, documents, payments, bank,
//! recon) backs these proofs — plus the lane's own DDL applied on top,
//! an extra service principal the emitted jobs resolve as, and helpers
//! for the P08 queue plus planted legacy `ai_automation_definitions`
//! rows.

#![allow(dead_code)]

/// `finance_harness::fixtures` (reached through `sme_fx`'s own module
/// tree) refers to `crate::common` — in this file's standalone test
/// binary that root is this file, so `common` must also be declared
/// here. The same file loads twice (here and as `sme_fx::common`) —
/// the deliberate double-load the sme support already carries.
#[allow(clippy::duplicate_mod)]
mod common;

/// The A02 fixture — byte-identical include; its own `mod common` /
/// `mod finance_harness` resolve against `tests/` for its standalone
/// compile (the same deliberate double-load the sme support carries).
#[allow(clippy::duplicate_mod)]
#[path = "finance_agent_sme_support.rs"]
pub mod sme_fx;

/// The lane's canonical tenant DDL — byte-identical include of the
/// proposal's `ddl.rs` (itself `include_str!`ing `migrations/tenant.sql`).
#[allow(dead_code)]
#[path = "../../src/finance/copilot/enterprise/ddl.rs"]
pub mod enterprise_ddl;

use sea_orm::{ConnectionTrait, Statement};
use uuid::Uuid;

use core_lib::finance::{authorization, identity};
use sme_fx::Fx;

pub use sme_fx::COPILOT_CAPS;

/// The A03-only extras the fixture boots on top of the A02 fixture.
pub struct Ex {
    /// The service principal emitted `agent.automation.run` jobs resolve
    /// as — full DATA_ENTRY caps, entity+book bound.
    pub worker_principal_id: Uuid,
    /// Its resolved ctx — used by the sweep + job runner.
    pub worker_ctx: authorization::ResolvedExecutionContext,
}

/// Apply the lane's tenant DDL and register the automation worker
/// principal. Runs after `sme_fx::fixture` (which already commits the
/// baseline lane).
pub async fn enterprise_setup(fx: &Fx) -> Ex {
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    ht.exec(enterprise_ddl::TENANT_DDL)
        .await
        .expect("enterprise tenant ddl");
    ht.commit().await.expect("enterprise ddl commit");

    let owner = fx.owner_ctx.principal().id();
    let sp = identity::register_service_principal(
        &fx.harness.registry,
        owner,
        fx.entity_id,
        "copilot-a03-worker",
        &COPILOT_CAPS
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>(),
        "vault://copilot/a03-worker",
        None,
    )
    .await
    .expect("register a03 worker sp");
    let worker_ctx = authorization::resolve_worker(
        &fx.harness.registry,
        sp.id,
        fx.tenant.tenant_id,
        &authorization::RequestSelection {
            entity_id: Some(fx.entity_id),
            book_id: Some(fx.book_id),
            correlation_id: Some("copilot-a03-worker".into()),
            causation_id: None,
        },
    )
    .await
    .expect("a03 worker ctx");
    Ex {
        worker_principal_id: sp.id,
        worker_ctx,
    }
}

/// Plant a legacy `ai_automation_definitions` row (the frozen import
/// source) directly — it is a fixture input, not a write path under
/// test. `trigger`/`steps`/`action` are JSONB NOT NULL.
pub async fn insert_legacy_definition(
    fx: &Fx,
    name: &str,
    trigger: serde_json::Value,
    steps: serde_json::Value,
    action: serde_json::Value,
) -> Uuid {
    let id = Uuid::new_v4();
    let owner = fx.owner_ctx.principal().id();
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    ht.tx
        .execute(Statement::from_sql_and_values(
            sea_orm::DbBackend::Postgres,
            "INSERT INTO ai_automation_definitions \
             (id, owner_user_id, name, trigger, steps, action, required_scope) \
             VALUES ($1::uuid, $2::uuid, $3, $4::jsonb, $5::jsonb, $6::jsonb, 'copilot:write')",
            vec![
                id.to_string().into(),
                owner.to_string().into(),
                name.into(),
                trigger.to_string().into(),
                steps.to_string().into(),
                action.to_string().into(),
            ],
        ))
        .await
        .expect("insert legacy definition");
    ht.commit().await.expect("legacy insert commit");
    id
}

/// Raw tenant-table read helper — one scalar.
pub async fn tenant_scalar(fx: &Fx, sql: &str) -> Option<String> {
    fx.harness
        .pool_conn()
        .await
        .query_one(sea_orm::Statement::from_string(
            sea_orm::DbBackend::Postgres,
            sql.to_string(),
        ))
        .await
        .ok()
        .flatten()
        .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
}

/// The `jobs` table row-count for one automation — the canonical run
/// journal's emitted rows.
pub async fn automation_job_count(fx: &Fx, automation_id: &Uuid) -> i64 {
    tenant_scalar(
        fx,
        &format!(
            "SELECT count(*)::text AS v FROM {} WHERE input->>'automation_id' = '{automation_id}'",
            fx.tenant.table("jobs")
        ),
    )
    .await
    .and_then(|s| s.parse().ok())
    .unwrap_or(-1)
}

/// One job row's `(state, result)` for assertions on the journal.
pub async fn job_row(fx: &Fx, job_id: &Uuid) -> Option<(String, Option<String>)> {
    let row = fx
        .harness
        .pool_conn()
        .await
        .query_one(sea_orm::Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT state::text AS state, result::text AS result, \
                 last_error_code, last_error_reason FROM {} WHERE job_id = '{job_id}'",
                fx.tenant.table("jobs")
            ),
        ))
        .await
        .ok()
        .flatten()?;
    let state = row.try_get::<Option<String>>("", "state").ok()??;
    let mut result = row.try_get::<Option<String>>("", "result").ok()?;
    // Surface the worker's recorded failure next to the result — a
    // retried/dead-lettered job explains itself in the assert.
    if let (Some(code), Some(reason)) = (
        row.try_get::<Option<String>>("", "last_error_code").ok()?,
        row.try_get::<Option<String>>("", "last_error_reason")
            .ok()?,
    ) {
        result = Some(format!("{result:?} err:{code}:{reason}"));
    }
    Some((state, result))
}

/// Idem-key lookup for committed command rows — proves preview/execute
/// artifacts rode the command path, not a backdoor.
pub async fn table_count(fx: &Fx, table: &str, where_clause: &str) -> i64 {
    tenant_scalar(
        fx,
        &format!(
            "SELECT count(*)::text AS v FROM {} WHERE {where_clause}",
            fx.tenant.table(table)
        ),
    )
    .await
    .and_then(|s| s.parse().ok())
    .unwrap_or(-1)
}
