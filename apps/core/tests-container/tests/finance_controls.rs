//! X01 real-Postgres proofs for the controls lane (handoff §15.1 + §20 +
//! §22 + §25 acceptance: "Acknowledge does not equal repaired; Stale
//! sources cannot produce authoritative clean state; Threshold policies
//! explain results" and "No anomaly-only autonomous financial effects").
//!
//! Proven here, against the real DB:
//! - a firing control materializes a dedupe-keyed P10 WorkItem — re-firing
//!   the same unresolved anomaly never duplicates it;
//! - `controls.alerts.acknowledge` records the ack and snoozes the item
//!   but the control keeps evaluating and keeps reporting the anomaly —
//!   ack never resolves;
//! - resolution arrives ONLY through a re-evaluation that finds fresh
//!   source evidence clean (the dead letter resolved, the period closed,
//!   the divergence gone);
//! - a stale/unavailable source reports UNAVAILABLE — never CLEAN;
//! - every verdict carries the policy id + revision and the inputs that
//!   produced it (`control_evaluations.inputs`);
//! - controls are read-only over domain tables — an evaluation writes only
//!   `control_*` rows + the P10 WorkItems that are its sanctioned output;
//! - a required WorkItem resolved (or dismissed — impossible) while its
//!   anomaly still fires is reopened by the next evaluation;
//! - the full §15.1 control set evaluates deterministically end-to-end.
//!
//! `#[path]`-include of `src/finance/controls/mod.rs` — identical bytes
//! to the post-wiring build. The tenant DDL applied is the byte-identical
//! `controls::ddl::TENANT_DDL` proposed for tenant_template.

mod common;
mod finance_harness;

// ---- crate-path shims for the #[path]-included module ---------------------
mod db {
    pub use core_lib::db::*;
}
mod errors {
    pub use core_lib::errors::*;
}
#[allow(unused_imports)]
mod finance {
    pub mod context {
        pub use core_lib::finance::context::*;
    }
    pub mod authorization {
        pub use core_lib::finance::authorization::*;
    }
    pub mod commands {
        pub use core_lib::finance::commands::*;
    }
    pub mod workflow {
        pub use core_lib::finance::workflow::*;
    }
    pub mod jobs {
        pub use core_lib::finance::jobs::*;
    }
    /// The included controls tree sees itself through
    /// `crate::finance::controls::*` — map that to the `#[path]`-included
    /// module below, like the post-wiring crate.
    pub mod controls {
        #[allow(unused_imports)]
        pub use crate::controls::*;
    }
}

#[allow(dead_code)]
#[path = "../../src/finance/controls/mod.rs"]
pub mod controls;

use chrono::{DateTime, NaiveDate, Utc};
use sea_orm::{ConnectionTrait, Statement};
use serde_json::{json, Value};
use uuid::Uuid;

use core_lib::finance::authorization::{self, ResolvedExecutionContext};
use core_lib::finance::commands::uow::Execution;
use core_lib::finance::context;

use core_lib::finance::{identity, workflow};
use core_lib::workspaces::OWNER_SCOPES;
use finance_harness::assertions::snapshot_table;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};

use controls::service;
use controls::types::*;

fn skip() -> bool {
    std::env::var("SKIP_DOCKER_TESTS").is_ok()
}

const EVAL_NOW: &str = "2026-10-05T00:00:00Z";

struct Fx {
    harness: FinanceHarness,
    tenant: TenantFixture,
    book_id: Uuid,
    entity_id: Uuid,
    owner: Uuid,
    owner_ctx: ResolvedExecutionContext,
    reader_ctx: ResolvedExecutionContext,
    denied_ctx: ResolvedExecutionContext,
    funding_account_id: Uuid,
    party_id: Uuid,
    june_period_id: Uuid,
}

async fn fixture(label: &str) -> Option<Fx> {
    let harness = FinanceHarness::boot(label).await?;
    let tenant = harness.pool_tenant(label).await;

    harness
        .registry
        .catalog
        .execute_unprepared(authorization::ddl::CATALOG_DDL)
        .await
        .expect("P05 catalog ddl");

    let pool = harness.pool_conn().await;
    pool.execute_unprepared(&format!(
        "INSERT INTO {} (base_currency,country,fiscal_year_start_month,business_type) \
         VALUES ('USD','US',1,'service')",
        tenant.table("workspace_preferences")
    ))
    .await
    .expect("workspace preferences seed");

    let owner = Uuid::new_v4();
    let reader = Uuid::new_v4();
    let denied = Uuid::new_v4();
    for user in [owner, reader, denied] {
        catalog_insert_user(&harness, user).await;
    }
    catalog_assign(
        &harness,
        owner,
        tenant.tenant_id,
        "COMPANY_OWNER",
        &scopes_sql(OWNER_SCOPES),
    )
    .await;
    // EXTERNAL_AUDITOR's base set carries audit:read, effective through the
    // ledger:read perimeter scope. DATA_ENTRY lacks audit:read AND
    // policy:manage in its base set — writes and reads both deny.
    catalog_assign(
        &harness,
        reader,
        tenant.tenant_id,
        "EXTERNAL_AUDITOR",
        &scopes_sql(&["ledger:read"]),
    )
    .await;
    catalog_assign(
        &harness,
        denied,
        tenant.tenant_id,
        "DATA_ENTRY",
        &scopes_sql(&["ledger:read", "ledger:write"]),
    )
    .await;

    let mapped = identity::map_existing_tenant(&harness.registry, tenant.tenant_id)
        .await
        .expect("map tenant");

    let ht = harness.begin_tx(&tenant).await;
    let book = context::provision_primary_book(&ht.tx, mapped.entity_id, "GL", "General ledger")
        .await
        .expect("primary book");
    for ddl in [
        core_lib::finance::commands::ddl::TENANT_DDL,
        core_lib::finance::jobs::ddl::JOBS_TENANT_DDL,
        core_lib::finance::evidence::ddl::TENANT_DDL,
        core_lib::finance::workflow::ddl::WORKFLOW_TENANT_DDL,
        core_lib::finance::commercial::master_data::TENANT_DDL,
        core_lib::finance::posting::ddl::TENANT_DDL,
        core_lib::finance::commercial::documents::ddl::TENANT_DDL,
        core_lib::finance::settlements::ddl::TENANT_DDL,
        core_lib::finance::banking::TENANT_DDL,
        core_lib::finance::integrations::payments::ddl::TENANT_DDL,
        controls::ddl::TENANT_DDL,
    ] {
        ht.exec(ddl).await.expect("tenant ddl");
    }

    let year = context::create_fiscal_year(
        &ht.tx,
        &context::NewFiscalYear {
            book_id: book.id,
            code: "FY26".into(),
            start_date: context::AccountingDate::parse("2026-01-01").unwrap(),
            end_date: context::AccountingDate::parse("2027-01-01").unwrap(),
        },
    )
    .await
    .expect("fiscal year");
    let mut june_period_id = Uuid::nil();
    for (seq, name, start, end) in [
        (6, "2026-06", "2026-06-01", "2026-07-01"),
        (7, "2026-07", "2026-07-01", "2026-08-01"),
    ] {
        let period = context::create_fiscal_period(
            &ht.tx,
            &context::NewFiscalPeriod {
                fiscal_year_id: year.id,
                book_id: book.id,
                seq,
                name: name.into(),
                start_date: context::AccountingDate::parse(start).unwrap(),
                end_date: context::AccountingDate::parse(end).unwrap(),
            },
        )
        .await
        .expect("fiscal period");
        if seq == 6 {
            june_period_id = period.id;
        }
    }

    ht.exec(
        "INSERT INTO chart_of_accounts \
         (account_number, account_name, account_type, current_balance, is_active) \
         VALUES \
         ('1000','Operating bank','ASSET',0,true), \
         ('2100','Accounts payable','LIABILITY',0,true), \
         ('4000','Revenue','REVENUE',0,true)",
    )
    .await
    .expect("chart seed");

    let party_id = Uuid::new_v4();
    ht.exec(&format!(
        "INSERT INTO parties (party_id, entity_id, display_name, party_kind, \
         created_command_id, created_by_kind, created_by_id) \
         VALUES ('{party_id}', '{}', 'Vendor Corp', 'ORGANIZATION', '{}', 'USER', '{owner}')",
        mapped.entity_id,
        Uuid::new_v4()
    ))
    .await
    .expect("party seed");

    let funding_account_id: Uuid = ht
        .tx
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            "SELECT id::text AS v FROM chart_of_accounts WHERE account_number = '1000'".to_string(),
        ))
        .await
        .expect("account lookup")
        .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
        .and_then(|s| Uuid::parse_str(&s).ok())
        .expect("account row");
    ht.commit().await.expect("fixture commit");

    let owner_ctx = resolve(&harness, &tenant, &owner, mapped.entity_id, book.id).await;
    let reader_ctx = resolve(&harness, &tenant, &reader, mapped.entity_id, book.id).await;
    let denied_ctx = resolve(&harness, &tenant, &denied, mapped.entity_id, book.id).await;

    Some(Fx {
        harness,
        tenant,
        book_id: book.id,
        entity_id: mapped.entity_id,
        owner,
        owner_ctx,
        reader_ctx,
        denied_ctx,
        funding_account_id,
        party_id,
        june_period_id,
    })
}

async fn resolve(
    harness: &FinanceHarness,
    tenant: &TenantFixture,
    user: &Uuid,
    entity_id: Uuid,
    book_id: Uuid,
) -> authorization::ResolvedExecutionContext {
    authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&user.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(entity_id),
            book_id: Some(book_id),
            correlation_id: Some("corr-x01".into()),
            causation_id: None,
        },
    )
    .await
    .expect("resolve ctx")
}

async fn catalog_insert_user(h: &FinanceHarness, user: Uuid) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@x01.test','!external-auth','','') \
             ON CONFLICT (id) DO NOTHING"
        ))
        .await
        .unwrap();
}

async fn catalog_assign(h: &FinanceHarness, user: Uuid, tenant: Uuid, role: &str, scopes: &str) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.tenant_assignments \
             (user_id,tenant_id,assigned_role,granted_scopes) \
             VALUES ('{user}','{tenant}','{role}',{scopes})"
        ))
        .await
        .unwrap();
}

fn scopes_sql(scopes: &[&str]) -> String {
    format!(
        "ARRAY[{}]::text[]",
        scopes
            .iter()
            .map(|s| format!("'{s}'"))
            .collect::<Vec<_>>()
            .join(",")
    )
}

fn eval_at(ts: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(ts)
        .unwrap()
        .with_timezone(&Utc)
}

// ---- source seeders --------------------------------------------------------

/// One unresolved `dead_letters` row — the failed-execution control's
/// source fact (P08's canonical permanent-failure surface).
async fn seed_dead_letter(fx: &Fx, recorded_at: &str, resolved: bool) -> Uuid {
    let dl = Uuid::new_v4();
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    ht.exec(&format!(
        "INSERT INTO dead_letters \
         (dead_letter_id, dedupe_key, source_kind, source_id, reason_code, \
          safe_detail, action_hints, entity_id, recorded_at, resolved_at) \
         VALUES ('{dl}', 'dl-src:{dl}', 'effect', '{}', 'TEST_FAULT', \
          '{{}}'::jsonb, '[]'::jsonb, '{}', '{recorded_at}', {})",
        Uuid::new_v4(),
        fx.entity_id,
        if resolved {
            format!("'{recorded_at}'")
        } else {
            "NULL".to_string()
        }
    ))
    .await
    .expect("dead letter seed");
    ht.commit().await.expect("seed commit");
    dl
}

/// A RECORDED payment row — source for unmatched-residual (unapplied)
/// and missing-evidence (evidence_id NULL).
async fn seed_payment(
    fx: &Fx,
    amount: &str,
    unapplied: &str,
    evidence: bool,
    created_at: &str,
) -> Uuid {
    let payment_id = Uuid::new_v4();
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    ht.exec(&format!(
        "INSERT INTO payment_records \
         (payment_id, entity_id, kind, direction, party_id, book_id, currency, \
          amount, accounting_date, funding_account_id, source_ref, channel, \
          evidence_id, settlement_side, settlement_id, unapplied_amount, \
          lifecycle, created_command_id, created_at) \
         VALUES ('{payment_id}', '{}', 'PAYMENT', 'OUT', '{}', '{}', 'USD', \
          '{amount}', '2026-09-15', '{}', 'src-{payment_id}', 'MANUAL', {}, \
          'AP', '{}', '{unapplied}', 'RECORDED', '{}', '{created_at}')",
        fx.entity_id,
        fx.party_id,
        fx.book_id,
        fx.funding_account_id,
        if evidence {
            format!("'{}'", Uuid::new_v4())
        } else {
            "NULL".to_string()
        },
        Uuid::new_v4(),
        Uuid::new_v4()
    ))
    .await
    .expect("payment seed");
    ht.commit().await.expect("seed commit");
    payment_id
}

/// Two committed bank lines sharing one fingerprint — the duplicate-risk
/// source fact. `ambiguous` mirrors what K01's commit writes.
async fn seed_ambiguous_pair(fx: &Fx) -> (Uuid, String) {
    let account = Uuid::new_v4();
    let import = Uuid::new_v4();
    let fingerprint = format!("{:0>64}", "abc123deadbeef");
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    ht.exec(&format!(
        "INSERT INTO bank_accounts (bank_account_id, entity_id, account_key, \
         display_name, institution, currency, external_ref_masked, connector, \
         posting_role, opened_command_id, opened_by_kind, opened_by_id) \
         VALUES ('{account}', '{}', 'CHK-1', 'Checking', 'Test Bank', 'USD', \
         '****1234', 'CSV', 'LEDGER', '{}', 'USER', '{}')",
        fx.entity_id,
        Uuid::new_v4(),
        fx.owner
    ))
    .await
    .expect("bank account");
    ht.exec(&format!(
        "INSERT INTO bank_imports (import_id, entity_id, bank_account_id, \
         source_kind, source_name, source_sha256, content, content_bytes, \
         parser_name, parser_version, mapping, status, staged_command_id, \
         committed_command_id, staged_by_kind, staged_by_id, staged_at, committed_at) \
         VALUES ('{import}', '{}', '{account}', 'CSV', 'stmt.csv', '{:0>64}', \
         decode('deadbeef','hex'), 8, 'csv-v1', 1, '{{}}'::jsonb, 'COMMITTED', \
         '{}', '{}', 'USER', '{}', '2026-09-01T00:00:00Z', '2026-09-01T00:00:00Z')",
        fx.entity_id,
        "feedface",
        Uuid::new_v4(),
        Uuid::new_v4(),
        fx.owner
    ))
    .await
    .expect("bank import");
    for idx in 0..2 {
        let staged = Uuid::new_v4();
        let line = Uuid::new_v4();
        let row_key = format!("{:0>64}", format!("key{idx}"));
        ht.exec(&format!(
            "INSERT INTO bank_import_rows (staged_row_id, import_id, entity_id, \
             bank_account_id, row_index, source_row_key, line_fingerprint, \
             booking_date, amount, currency, direction, raw, status) \
             VALUES ('{staged}', '{import}', '{}', '{account}', {idx}, '{row_key}', \
             '{fingerprint}', '2026-09-01', '100.0000', 'USD', 'CREDIT', '{{}}'::jsonb, \
             'COMMITTED')",
            fx.entity_id
        ))
        .await
        .expect("staged row");
        ht.exec(&format!(
            "INSERT INTO bank_statement_lines (bank_line_id, import_id, \
             staged_row_id, entity_id, bank_account_id, source_row_key, \
             line_fingerprint, booking_date, amount, currency, direction, raw, \
             ambiguous, recon_status, commit_command_id, committed_at) \
             VALUES ('{line}', '{import}', '{staged}', '{}', '{account}', '{row_key}', \
             '{fingerprint}', '2026-09-01', '100.0000', 'USD', 'CREDIT', '{{}}'::jsonb, \
             TRUE, 'QUEUED', '{}', '2026-09-01T00:00:00Z')",
            fx.entity_id,
            Uuid::new_v4()
        ))
        .await
        .expect("bank line");
    }
    ht.commit().await.expect("seed commit");
    (account, fingerprint)
}

/// An ACTIVE provider connection with no heartbeat event — the
/// connector-freshness source fact when `created_at` is old.
async fn seed_connection(fx: &Fx, created_at: &str) -> Uuid {
    let account = Uuid::new_v4();
    let conn = Uuid::new_v4();
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    ht.exec(&format!(
        "INSERT INTO bank_accounts (bank_account_id, entity_id, account_key, \
         display_name, institution, currency, external_ref_masked, connector, \
         posting_role, opened_command_id, opened_by_kind, opened_by_id) \
         VALUES ('{account}', '{}', 'PSP-1', 'PSP clearing', 'Test PSP', 'USD', \
         '****9876', 'MANUAL', 'LEDGER', '{}', 'USER', '{}')",
        fx.entity_id,
        Uuid::new_v4(),
        fx.owner
    ))
    .await
    .expect("bank account");
    ht.exec(&format!(
        "INSERT INTO provider_connections (connection_id, entity_id, provider, \
         connection_key, connector_impl, mode, status, webhook_secret, \
         bank_account_id, created_command_id, created_at) \
         VALUES ('{conn}', '{}', 'testpsp', 'conn-1', 'testimpl', 'SANDBOX', \
         'ACTIVE', 'whsec-test', '{account}', '{}', '{created_at}')",
        fx.entity_id,
        Uuid::new_v4()
    ))
    .await
    .expect("connection");
    ht.commit().await.expect("seed commit");
    conn
}

/// An overdue OPEN work item through the real P10 writer.
async fn seed_overdue_item(fx: &Fx, due_at: &str) -> Uuid {
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    let (item, _) = workflow::workitem::create(
        &ht.tx,
        &fx.owner_ctx,
        &workflow::types::NewWorkItem {
            item_type: "REVIEW_TASK".into(),
            book_id: Some(fx.book_id),
            source_kind: Some("payment_records".into()),
            source_id: Some(Uuid::new_v4().to_string()),
            source_version: None,
            title_key: "workitem.review".into(),
            safe_parameters: json!({}),
            reason_code: Some("MANUAL_REVIEW".into()),
            priority: 50,
            due_at: Some(
                DateTime::parse_from_rfc3339(due_at)
                    .unwrap()
                    .with_timezone(&Utc),
            ),
            queue: "reconcilers".into(),
            available_actions: json!([]),
            blocked_reasons: json!([]),
            evidence_refs: json!([]),
            required: false,
            dedupe_key: format!("overdue-{}", Uuid::new_v4()),
        },
    )
    .await
    .expect("overdue item seed");
    ht.commit().await.expect("seed commit");
    item.work_item_id
}

/// A book journal whose source_event_id has no projected_ledger_entries
/// row — the projection-parity divergence.
async fn seed_unprojected_journal(fx: &Fx) -> (Uuid, Uuid) {
    let journal_id = Uuid::new_v4();
    let source_event_id = Uuid::new_v4();
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    ht.exec(&format!(
        "INSERT INTO book_journals (id, book_id, entity_id, fiscal_period_id, \
         head_seq, accounting_date, description, source_event_id, command_id, created_at) \
         VALUES ('{journal_id}', '{}', '{}', '{}', 7, '2026-09-15', 'seed', \
         '{source_event_id}', '{}', '2026-09-15T00:00:00Z')",
        fx.book_id,
        fx.entity_id,
        fx.june_period_id,
        Uuid::new_v4()
    ))
    .await
    .expect("journal seed");
    ht.commit().await.expect("seed commit");
    (journal_id, source_event_id)
}

// ---- query helpers ---------------------------------------------------------

async fn query_row(fx: &Fx, sql: &str) -> Option<sea_orm::QueryResult> {
    fx.harness
        .pool_conn()
        .await
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            sql.to_string(),
        ))
        .await
        .expect("query")
}

async fn query_col(fx: &Fx, sql: &str, col: &str) -> Option<String> {
    query_row(fx, sql)
        .await
        .and_then(|r| r.try_get::<Option<String>>("", col).ok().flatten())
}

async fn finding_state(fx: &Fx, dedupe_key: &str) -> (String, Option<String>) {
    let row = query_row(
        fx,
        &format!(
            "SELECT state, work_item_id::text AS wi FROM {} \
             WHERE dedupe_key = '{dedupe_key}'",
            fx.tenant.table("control_findings")
        ),
    )
    .await
    .expect("finding exists");
    let state: String = row.try_get("", "state").unwrap();
    let wi = row.try_get::<Option<String>>("", "wi").unwrap();
    (state, wi)
}

async fn work_item(fx: &Fx, work_item_id: &str) -> (String, Option<String>) {
    let row = query_row(
        fx,
        &format!(
            "SELECT status::text AS st, source_version::text AS sv FROM {} \
             WHERE work_item_id = '{work_item_id}'",
            fx.tenant.table("work_items")
        ),
    )
    .await
    .expect("work item exists");
    let st: String = row.try_get("", "st").unwrap();
    let sv = row.try_get::<Option<String>>("", "sv").unwrap();
    (st, sv)
}

async fn work_item_count(fx: &Fx, dedupe_key: &str) -> i64 {
    query_col(
        fx,
        &format!(
            "SELECT COUNT(*)::text AS v FROM {} WHERE dedupe_key = '{dedupe_key}'",
            fx.tenant.table("work_items")
        ),
        "v",
    )
    .await
    .unwrap()
    .parse()
    .unwrap()
}

fn committed_result(exec: &Execution) -> &serde_json::Value {
    match exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt
            .result
            .as_ref()
            .expect("receipt carries a result payload"),
    }
}

// ---- tests -----------------------------------------------------------------

/// §15.1 — a firing control materializes exactly one WorkItem; re-firing
/// the same unresolved anomaly dedupes on (entity, dedupe_key).
#[tokio::test]
async fn x01_firing_materializes_deduped_workitem() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("x01-dedupe").await else {
        return;
    };

    service::seed_defaults(&fx.harness.registry, &fx.owner_ctx, "x01-seed-1")
        .await
        .expect("seed");

    let dl = seed_dead_letter(&fx, "2026-09-20T00:00:00Z", false).await;

    let exec = service::evaluate(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x01-eval-1",
        service::EvaluateSpec {
            control_key: Some("failed-execution".into()),
            evaluated_at: Some(eval_at(EVAL_NOW)),
        },
    )
    .await
    .expect("evaluate");

    let result = committed_result(&exec);
    let eval = &result["evaluations"][0];
    assert_eq!(eval["verdict"], "FIRING");
    assert_eq!(eval["subject_count"], 1);

    // One finding + one work item, dedupe-keyed on the dead letter (the
    // shared P10 key: dead-letter:<dl_id>).
    let dedupe = format!("dead-letter:{dl}");
    assert_eq!(work_item_count(&fx, &dedupe).await, 1);
    let (state, wi) = finding_state(&fx, &dedupe).await;
    assert_eq!(state, "OPEN");
    let wi = wi.expect("finding links the work item");
    let (status, _) = work_item(&fx, &wi).await;
    assert_eq!(status, "OPEN");

    // Re-evaluate: no new finding, no new work item.
    service::evaluate(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x01-eval-2",
        service::EvaluateSpec {
            control_key: Some("failed-execution".into()),
            evaluated_at: Some(eval_at(EVAL_NOW)),
        },
    )
    .await
    .expect("re-evaluate");
    assert_eq!(work_item_count(&fx, &dedupe).await, 1);
    let finding_count: i64 = query_col(
        &fx,
        &format!(
            "SELECT COUNT(*)::text AS v FROM {} WHERE dedupe_key = '{dedupe}'",
            fx.tenant.table("control_findings")
        ),
        "v",
    )
    .await
    .unwrap()
    .parse()
    .unwrap();
    assert_eq!(finding_count, 1);
}

/// §15.1/§25 — acknowledge records the ack and snoozes the item, but the
/// invariant stays broken: the next evaluation still reports FIRING and
/// the finding is not resolved.
#[tokio::test]
async fn x01_acknowledge_is_not_repair() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("x01-ack").await else {
        return;
    };

    service::seed_defaults(&fx.harness.registry, &fx.owner_ctx, "x01-seed-2")
        .await
        .expect("seed");
    let dl = seed_dead_letter(&fx, "2026-09-20T00:00:00Z", false).await;

    service::evaluate(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x01-eval-3",
        service::EvaluateSpec {
            control_key: Some("failed-execution".into()),
            evaluated_at: Some(eval_at(EVAL_NOW)),
        },
    )
    .await
    .expect("evaluate");

    let dedupe = format!("dead-letter:{dl}");
    let finding_id = query_col(
        &fx,
        &format!(
            "SELECT finding_id::text AS v FROM {} WHERE dedupe_key = '{dedupe}'",
            fx.tenant.table("control_findings")
        ),
        "v",
    )
    .await
    .unwrap();

    let ack = service::acknowledge_alert(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x01-ack-1",
        service::AcknowledgeSpec {
            finding_id: Uuid::parse_str(&finding_id).unwrap(),
            note: Some("triaged".into()),
            snooze_secs: 86_400,
        },
    )
    .await
    .expect("acknowledge");
    let ack_result = committed_result(&ack);
    assert_eq!(ack_result["resolved"], false, "ack never resolves");
    assert_eq!(ack_result["state"], "ACKED");

    let (state, wi) = finding_state(&fx, &dedupe).await;
    assert_eq!(state, "ACKED");
    let (status, _) = work_item(&fx, &wi.unwrap()).await;
    assert_eq!(status, "SNOOZED");

    // The control keeps evaluating: the anomaly still fires, the finding
    // stays ACKED (never RESOLVED without new source evidence).
    let exec = service::evaluate(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x01-eval-4",
        service::EvaluateSpec {
            control_key: Some("failed-execution".into()),
            evaluated_at: Some(eval_at(EVAL_NOW)),
        },
    )
    .await
    .expect("re-evaluate");
    let result = committed_result(&exec);
    assert_eq!(result["evaluations"][0]["verdict"], "FIRING");
    assert_eq!(result["evaluations"][0]["open_findings"], 1);
    let (state, _) = finding_state(&fx, &dedupe).await;
    assert_eq!(state, "ACKED");
}

/// §15.1/§25 — resolution requires NEW source evidence. Removing the
/// anomaly (dead letter resolved) makes the next evaluation resolve the
/// finding + the WorkItem in the same tx.
#[tokio::test]
async fn x01_resolution_requires_new_source_evidence() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("x01-resolve").await else {
        return;
    };

    service::seed_defaults(&fx.harness.registry, &fx.owner_ctx, "x01-seed-3")
        .await
        .expect("seed");
    let dl = seed_dead_letter(&fx, "2026-09-20T00:00:00Z", false).await;
    let dedupe = format!("dead-letter:{dl}");

    service::evaluate(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x01-eval-5",
        service::EvaluateSpec {
            control_key: Some("failed-execution".into()),
            evaluated_at: Some(eval_at(EVAL_NOW)),
        },
    )
    .await
    .expect("evaluate");

    // Acknowledging first does NOT resolve — verified above. Now produce
    // new source evidence: the dead letter is resolved (P08's surface).
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    ht.exec(&format!(
        "UPDATE dead_letters SET resolved_at = NOW(), resolution = 'replayed' \
         WHERE dead_letter_id = '{dl}'"
    ))
    .await
    .expect("resolve dead letter");
    ht.commit().await.expect("commit");

    let exec = service::evaluate(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x01-eval-6",
        service::EvaluateSpec {
            control_key: Some("failed-execution".into()),
            evaluated_at: Some(eval_at(EVAL_NOW)),
        },
    )
    .await
    .expect("re-evaluate");
    let result = committed_result(&exec);
    assert_eq!(result["evaluations"][0]["verdict"], "CLEAN");
    assert_eq!(result["evaluations"][0]["resolved_findings"], 1);

    let (state, wi) = finding_state(&fx, &dedupe).await;
    assert_eq!(state, "RESOLVED");
    let (status, _) = work_item(&fx, &wi.unwrap()).await;
    assert_eq!(status, "RESOLVED");
}

/// §15.1/§20 — a stale or unavailable source reports UNAVAILABLE, never
/// an authoritative CLEAN, and leaves prior findings untouched.
#[tokio::test]
async fn x01_stale_source_reports_unavailable() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("x01-stale").await else {
        return;
    };

    // Register a control whose policy declares the source must be fresher
    // than 10 minutes at evaluation time.
    service::register_definition(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x01-reg-1",
        service::RegisterSpec {
            control_key: "stale-probe".into(),
            name: "Stale source probe".into(),
            source_kind: ControlSource::UnmatchedResidual,
            severity: Severity::Warn,
            owner: "finance-ops".into(),
            queue: None,
            required: true,
            enabled: true,
            description: "proves stale sources never report clean".into(),
            policy: service::PolicyInput {
                effective_from: NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
                params: json!({
                    "min_age_secs": 1_000_000_000i64, // nothing qualifies
                    "source_max_age_secs": 600i64,
                }),
            },
        },
    )
    .await
    .expect("register");

    // The newest source row is ~34 days stale at the evaluation cutoff.
    seed_payment(&fx, "50.0000", "0.0000", true, "2026-09-01T00:00:00Z").await;

    let exec = service::evaluate(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x01-eval-7",
        service::EvaluateSpec {
            control_key: Some("stale-probe".into()),
            evaluated_at: Some(eval_at(EVAL_NOW)),
        },
    )
    .await
    .expect("evaluate");
    let result = committed_result(&exec);
    let eval = &result["evaluations"][0];
    assert_eq!(eval["verdict"], "UNAVAILABLE");
    assert_eq!(eval["reason_code"], "source_stale");
    assert!(eval["subject_count"].as_i64().unwrap() == 0);

    // UNAVAILABLE creates no findings — it is not a clean bill.
    let findings: i64 = query_col(
        &fx,
        &format!(
            "SELECT COUNT(*)::text AS v FROM {}",
            fx.tenant.table("control_findings")
        ),
        "v",
    )
    .await
    .unwrap()
    .parse()
    .unwrap();
    assert_eq!(findings, 0);
}

/// §15.1 — every verdict carries the policy id + revision + the exact
/// inputs that produced it; threshold changes flip the verdict
/// deterministically (effective-dated policies).
#[tokio::test]
async fn x01_verdict_carries_policy_and_thresholds_flip() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("x01-policy").await else {
        return;
    };

    // Two revisions of one policy: before 2026-10-01 the residual age
    // threshold is huge (never fires); from 2026-10-01 it fires on
    // anything older than a day.
    service::register_definition(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x01-reg-2",
        service::RegisterSpec {
            control_key: "residual-aged".into(),
            name: "Unmatched residual aged".into(),
            source_kind: ControlSource::UnmatchedResidual,
            severity: Severity::Warn,
            owner: "finance-ops".into(),
            queue: None,
            required: true,
            enabled: true,
            description: "policy versioning probe".into(),
            policy: service::PolicyInput {
                effective_from: NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
                params: json!({ "min_age_secs": 999_999_999i64 }),
            },
        },
    )
    .await
    .expect("register r1");
    service::register_definition(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x01-reg-3",
        service::RegisterSpec {
            control_key: "residual-aged".into(),
            name: "Unmatched residual aged".into(),
            source_kind: ControlSource::UnmatchedResidual,
            severity: Severity::Warn,
            owner: "finance-ops".into(),
            queue: None,
            required: true,
            enabled: true,
            description: "policy versioning probe".into(),
            policy: service::PolicyInput {
                effective_from: NaiveDate::from_ymd_opt(2026, 10, 1).unwrap(),
                params: json!({ "min_age_secs": 86_400i64 }),
            },
        },
    )
    .await
    .expect("register r2");

    seed_payment(&fx, "75.0000", "75.0000", true, "2026-09-01T00:00:00Z").await;

    // Cutoff under revision 1 → CLEAN (threshold huge).
    let exec = service::evaluate(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x01-eval-8",
        service::EvaluateSpec {
            control_key: Some("residual-aged".into()),
            evaluated_at: Some(eval_at("2026-09-30T00:00:00Z")),
        },
    )
    .await
    .expect("eval r1");
    let result = committed_result(&exec);
    assert_eq!(result["evaluations"][0]["verdict"], "CLEAN");
    assert_eq!(result["evaluations"][0]["policy_revision"], 1);

    // Cutoff under revision 2 → FIRING, and the evaluation row explains
    // the inputs (observed age vs threshold) + policy version.
    let exec = service::evaluate(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x01-eval-9",
        service::EvaluateSpec {
            control_key: Some("residual-aged".into()),
            evaluated_at: Some(eval_at(EVAL_NOW)),
        },
    )
    .await
    .expect("eval r2");
    let result = committed_result(&exec);
    let eval = &result["evaluations"][0];
    assert_eq!(eval["verdict"], "FIRING");
    assert_eq!(eval["policy_revision"], 2);
    assert_eq!(eval["control_version"], 2);

    let eval_row = query_row(
        &fx,
        &format!(
            "SELECT policy_revision::text AS rev, inputs::text AS inputs FROM {} \
             WHERE control_id = (SELECT control_id FROM {} WHERE control_key = 'residual-aged') \
             ORDER BY evaluated_at DESC LIMIT 1",
            fx.tenant.table("control_evaluations"),
            fx.tenant.table("control_definitions")
        ),
    )
    .await
    .expect("evaluation row");
    assert_eq!(
        eval_row.try_get::<String>("", "rev").unwrap(),
        "2",
        "verdict carries the policy revision"
    );
    let inputs: Value = serde_json::from_str(&eval_row.try_get::<String>("", "inputs").unwrap())
        .expect("inputs json");
    assert_eq!(inputs["params"]["min_age_secs"], 86_400);
    assert!(
        inputs["subjects"]
            .as_array()
            .map(|s| !s.is_empty())
            .unwrap_or(false),
        "inputs explain which subjects fired"
    );
}

/// §15.1 — acked findings re-open when the anomaly materially changes
/// (the ack covered the observed value, not any later drift).
#[tokio::test]
async fn x01_acked_reopens_on_material_change() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("x01-reopen").await else {
        return;
    };

    service::seed_defaults(&fx.harness.registry, &fx.owner_ctx, "x01-seed-4")
        .await
        .expect("seed");
    // missing-evidence on an aged unevidenced payment.
    let payment = seed_payment(&fx, "100.0000", "100.0000", false, "2026-08-01T00:00:00Z").await;
    let dedupe = format!("ctrl:missing-evidence:{payment}");

    service::evaluate(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x01-eval-10",
        service::EvaluateSpec {
            control_key: Some("missing-evidence".into()),
            evaluated_at: Some(eval_at("2026-09-01T00:00:00Z")),
        },
    )
    .await
    .expect("evaluate");

    let finding_id = query_col(
        &fx,
        &format!(
            "SELECT finding_id::text AS v FROM {} WHERE dedupe_key = '{dedupe}'",
            fx.tenant.table("control_findings")
        ),
        "v",
    )
    .await
    .unwrap();
    service::acknowledge_alert(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x01-ack-2",
        service::AcknowledgeSpec {
            finding_id: Uuid::parse_str(&finding_id).unwrap(),
            note: None,
            snooze_secs: 3600,
        },
    )
    .await
    .expect("ack");

    // Same observation → still ACKED (ack covers the known value).
    service::evaluate(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x01-eval-11",
        service::EvaluateSpec {
            control_key: Some("missing-evidence".into()),
            evaluated_at: Some(eval_at("2026-09-01T06:00:00Z")),
        },
    )
    .await
    .expect("re-eval same");
    let (state, _) = finding_state(&fx, &dedupe).await;
    assert_eq!(state, "ACKED");

    // The anomaly materially changed (amount doubled) → back to OPEN and
    // the WorkItem reopens (version-bumped in place, never duplicated).
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    ht.exec(&format!(
        "UPDATE payment_records SET unapplied_amount = '200.0000', \
         row_version = row_version + 1 WHERE payment_id = '{payment}'"
    ))
    .await
    .expect("mutate payment");
    ht.commit().await.expect("commit");

    service::evaluate(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x01-eval-12",
        service::EvaluateSpec {
            control_key: Some("missing-evidence".into()),
            evaluated_at: Some(eval_at("2026-09-02T00:00:00Z")),
        },
    )
    .await
    .expect("re-eval changed");
    let (state, wi) = finding_state(&fx, &dedupe).await;
    assert_eq!(state, "OPEN");
    let (status, _) = work_item(&fx, &wi.unwrap()).await;
    assert_eq!(status, "OPEN");
    assert_eq!(work_item_count(&fx, &dedupe).await, 1);
}

/// §15.1 + hard rule — controls observe; they never write domain state.
/// An evaluation may write ONLY `control_*` rows + P10 work_items.
#[tokio::test]
async fn x01_evaluation_writes_no_domain_state() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("x01-nowrite").await else {
        return;
    };

    service::seed_defaults(&fx.harness.registry, &fx.owner_ctx, "x01-seed-5")
        .await
        .expect("seed");

    // Anomalies across four sources — every firing must still leave the
    // source rows byte-identical.
    seed_dead_letter(&fx, "2026-09-20T00:00:00Z", false).await;
    seed_payment(&fx, "10.0000", "10.0000", false, "2026-08-01T00:00:00Z").await;
    seed_ambiguous_pair(&fx).await;
    seed_connection(&fx, "2026-08-01T00:00:00Z").await;

    let conn = fx.harness.pool_conn().await;
    let before = [
        snapshot_table(&conn, &fx.tenant.schema, "dead_letters")
            .await
            .unwrap(),
        snapshot_table(&conn, &fx.tenant.schema, "payment_records")
            .await
            .unwrap(),
        snapshot_table(&conn, &fx.tenant.schema, "bank_statement_lines")
            .await
            .unwrap(),
        snapshot_table(&conn, &fx.tenant.schema, "provider_connections")
            .await
            .unwrap(),
        snapshot_table(&conn, &fx.tenant.schema, "fiscal_periods")
            .await
            .unwrap(),
        snapshot_table(&conn, &fx.tenant.schema, "book_journals")
            .await
            .unwrap(),
        snapshot_table(&conn, &fx.tenant.schema, "projected_ledger_entries")
            .await
            .unwrap(),
    ];

    service::evaluate(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x01-eval-13",
        service::EvaluateSpec {
            control_key: None,
            evaluated_at: Some(eval_at(EVAL_NOW)),
        },
    )
    .await
    .expect("evaluate all");

    let after = [
        snapshot_table(&conn, &fx.tenant.schema, "dead_letters")
            .await
            .unwrap(),
        snapshot_table(&conn, &fx.tenant.schema, "payment_records")
            .await
            .unwrap(),
        snapshot_table(&conn, &fx.tenant.schema, "bank_statement_lines")
            .await
            .unwrap(),
        snapshot_table(&conn, &fx.tenant.schema, "provider_connections")
            .await
            .unwrap(),
        snapshot_table(&conn, &fx.tenant.schema, "fiscal_periods")
            .await
            .unwrap(),
        snapshot_table(&conn, &fx.tenant.schema, "book_journals")
            .await
            .unwrap(),
        snapshot_table(&conn, &fx.tenant.schema, "projected_ledger_entries")
            .await
            .unwrap(),
    ];
    for (before, after) in before.iter().zip(after.iter()) {
        finance_harness::assertions::assert_unchanged(before, after, "domain state");
    }
}

/// §15.1 — the eight named controls evaluate end-to-end and the health
/// surface reports typed verdicts with source freshness metadata.
#[tokio::test]
async fn x01_full_control_set_and_health() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("x01-set").await else {
        return;
    };

    service::seed_defaults(&fx.harness.registry, &fx.owner_ctx, "x01-seed-6")
        .await
        .expect("seed");

    // One anomaly per source class:
    seed_dead_letter(&fx, "2026-09-20T00:00:00Z", false).await;
    seed_payment(&fx, "20.0000", "20.0000", false, "2026-08-01T00:00:00Z").await;
    seed_ambiguous_pair(&fx).await;
    seed_connection(&fx, "2026-08-01T00:00:00Z").await;
    seed_overdue_item(&fx, "2026-09-01T00:00:00Z").await;
    let (_journal, _event) = seed_unprojected_journal(&fx).await;
    // period-blocker: the June period (ends 2026-07-01, OPEN) is > 5 days
    // past its end at the evaluation cutoff.

    let exec = service::evaluate(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x01-eval-14",
        service::EvaluateSpec {
            control_key: None,
            evaluated_at: Some(eval_at(EVAL_NOW)),
        },
    )
    .await
    .expect("evaluate all");
    let result = committed_result(&exec);
    let evals = result["evaluations"].as_array().expect("evaluations array");
    assert_eq!(evals.len(), 8, "the §15.1 set evaluates");

    let verdict = |key: &str| {
        evals
            .iter()
            .find(|e| e["control_key"] == key)
            .map(|e| e["verdict"].as_str().unwrap().to_string())
            .unwrap_or_else(|| format!("missing:{key}"))
    };
    assert_eq!(verdict("connector-freshness"), "FIRING");
    assert_eq!(verdict("unmatched-residual"), "FIRING");
    assert_eq!(verdict("overdue-work"), "FIRING");
    assert_eq!(verdict("missing-evidence"), "FIRING");
    assert_eq!(verdict("duplicate-risk"), "FIRING");
    assert_eq!(verdict("failed-execution"), "FIRING");
    assert_eq!(verdict("period-blocker"), "FIRING");
    assert_eq!(verdict("projection-parity"), "FIRING");

    // Health surface: typed verdicts + freshness metadata per control.
    let health = service::health(&fx.harness.registry, &fx.reader_ctx)
        .await
        .expect("health");
    assert_eq!(health.controls.len(), 8);
    let fresh = health
        .controls
        .iter()
        .find(|c| c.control_key == "connector-freshness")
        .expect("freshness row");
    assert_eq!(fresh.last_verdict.as_deref(), Some("FIRING"));
    assert!(fresh.open_findings >= 1);
    assert!(fresh.last_evaluated_at.is_some());

    let findings = service::list_findings(
        &fx.harness.registry,
        &fx.reader_ctx,
        service::FindingQuery {
            state: Some(FindingState::Open),
            control_key: None,
            limit: 50,
        },
    )
    .await
    .expect("findings");
    assert!(findings.len() >= 7, "findings per firing control");
}

/// Capability gate: mutations need `policy:manage`; reads need
/// `audit:read`. Neither a ledger:read-only principal nor an
/// unscoped one may evaluate.
#[tokio::test]
async fn x01_capability_gates() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("x01-caps").await else {
        return;
    };

    let err = service::seed_defaults(&fx.harness.registry, &fx.denied_ctx, "x01-seed-d")
        .await
        .expect_err("policy:manage required");
    assert_eq!(err.code(), "FORBIDDEN");

    service::seed_defaults(&fx.harness.registry, &fx.owner_ctx, "x01-seed-7")
        .await
        .expect("seed");

    let err = service::evaluate(
        &fx.harness.registry,
        &fx.denied_ctx,
        "x01-eval-d",
        service::EvaluateSpec {
            control_key: Some("failed-execution".into()),
            evaluated_at: Some(eval_at(EVAL_NOW)),
        },
    )
    .await
    .expect_err("evaluate forbidden");
    assert_eq!(err.code(), "FORBIDDEN");

    let err = service::health(&fx.harness.registry, &fx.denied_ctx)
        .await
        .expect_err("audit:read required");
    assert_eq!(err.code(), "FORBIDDEN");

    // reader has audit:read → health works.
    service::health(&fx.harness.registry, &fx.reader_ctx)
        .await
        .expect("reader health");
}

/// A required WorkItem wrongly resolved while its anomaly still fires is
/// reopened in place by the next evaluation — never duplicated, never
/// left silent.
#[tokio::test]
async fn x01_terminal_item_reopens_while_anomaly_fires() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("x01-reopen-item").await else {
        return;
    };

    service::seed_defaults(&fx.harness.registry, &fx.owner_ctx, "x01-seed-8")
        .await
        .expect("seed");
    let dl = seed_dead_letter(&fx, "2026-09-20T00:00:00Z", false).await;
    let dedupe = format!("dead-letter:{dl}");

    service::evaluate(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x01-eval-15",
        service::EvaluateSpec {
            control_key: Some("failed-execution".into()),
            evaluated_at: Some(eval_at(EVAL_NOW)),
        },
    )
    .await
    .expect("evaluate");
    let (_, wi) = finding_state(&fx, &dedupe).await;
    let wi = wi.unwrap();

    // Someone force-resolves the item out-of-band (bug, manual SQL, a
    // future lane) while the invariant is still broken.
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    ht.exec(&format!(
        "UPDATE work_items SET status = 'RESOLVED', resolved_at = NOW(), \
         resolution = 'fat-finger', row_version = row_version + 1 \
         WHERE work_item_id = '{wi}'"
    ))
    .await
    .expect("force resolve");
    ht.commit().await.expect("commit");

    let exec = service::evaluate(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x01-eval-16",
        service::EvaluateSpec {
            control_key: Some("failed-execution".into()),
            evaluated_at: Some(eval_at(EVAL_NOW)),
        },
    )
    .await
    .expect("re-evaluate");
    let result = committed_result(&exec);
    assert_eq!(result["evaluations"][0]["verdict"], "FIRING");

    // P10's transition guard freezes terminal rows — the force-resolved
    // item can never reopen in place, so the alert comes back on a
    // superseding WorkItem under a rotated dedupe key, linked from the
    // same still-open finding. The terminal row stays untouched.
    let (status, _) = work_item(&fx, &wi).await;
    assert_eq!(status, "RESOLVED", "terminal rows are immutable");
    let (_, wi2) = finding_state(&fx, &dedupe).await;
    let wi2 = wi2.expect("finding links a live item");
    assert_ne!(wi2, wi, "successor item, not the frozen row");
    let (status2, _) = work_item(&fx, &wi2).await;
    assert_eq!(status2, "OPEN");
    // Exactly one item under the original dedupe key — the superseding
    // row carries the rotated key, so re-fires never double-alert.
    assert_eq!(work_item_count(&fx, &dedupe).await, 1);
    assert_eq!(
        work_item_count(&fx, &format!("{dedupe}#v2")).await,
        1,
        "the superseding WorkItem under the rotated key"
    );
}

/// Unavailable-source verdict does not disturb OPEN findings: a firing
/// control whose source later goes stale reports UNAVAILABLE and keeps
/// the existing alert alive.
#[tokio::test]
async fn x01_unavailable_preserves_open_findings() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("x01-stale-keep").await else {
        return;
    };

    service::register_definition(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x01-reg-4",
        service::RegisterSpec {
            control_key: "stale-probe-2".into(),
            name: "Stale probe".into(),
            source_kind: ControlSource::UnmatchedResidual,
            severity: Severity::Warn,
            owner: "finance-ops".into(),
            queue: None,
            required: true,
            enabled: true,
            description: "stale keeps findings".into(),
            policy: service::PolicyInput {
                effective_from: NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
                params: json!({
                    "min_age_secs": 60i64,
                    "source_max_age_secs": 999_999_999i64,
                }),
            },
        },
    )
    .await
    .expect("register");
    let payment = seed_payment(&fx, "5.0000", "5.0000", true, "2026-09-01T00:00:00Z").await;
    let dedupe = format!("ctrl:stale-probe-2:payment:{payment}");

    service::evaluate(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x01-eval-17",
        service::EvaluateSpec {
            control_key: Some("stale-probe-2".into()),
            evaluated_at: Some(eval_at("2026-09-10T00:00:00Z")),
        },
    )
    .await
    .expect("evaluate fresh");
    let (state, _) = finding_state(&fx, &dedupe).await;
    assert_eq!(state, "OPEN");

    // Tighten freshness so the same watermark is now stale → UNAVAILABLE.
    service::register_definition(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x01-reg-5",
        service::RegisterSpec {
            control_key: "stale-probe-2".into(),
            name: "Stale probe".into(),
            source_kind: ControlSource::UnmatchedResidual,
            severity: Severity::Warn,
            owner: "finance-ops".into(),
            queue: None,
            required: true,
            enabled: true,
            description: "stale keeps findings".into(),
            policy: service::PolicyInput {
                effective_from: NaiveDate::from_ymd_opt(2026, 9, 15).unwrap(),
                params: json!({
                    "min_age_secs": 60i64,
                    "source_max_age_secs": 60i64,
                }),
            },
        },
    )
    .await
    .expect("register tight");
    let exec = service::evaluate(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x01-eval-18",
        service::EvaluateSpec {
            control_key: Some("stale-probe-2".into()),
            evaluated_at: Some(eval_at(EVAL_NOW)),
        },
    )
    .await
    .expect("evaluate stale");
    let result = committed_result(&exec);
    assert_eq!(result["evaluations"][0]["verdict"], "UNAVAILABLE");

    // The open finding survived — the stale eval neither resolved nor
    // duplicated it.
    let (state, _) = finding_state(&fx, &dedupe).await;
    assert_eq!(state, "OPEN");
}

/// Seed is idempotent and register updates version the definition —
/// re-registering the same spec replays clean; changing the spec bumps
/// `version` and starts a new policy revision.
#[tokio::test]
async fn x01_registry_versioning() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("x01-registry").await else {
        return;
    };

    service::seed_defaults(&fx.harness.registry, &fx.owner_ctx, "x01-seed-9")
        .await
        .expect("seed");
    service::seed_defaults(&fx.harness.registry, &fx.owner_ctx, "x01-seed-9b")
        .await
        .expect("seed twice is a no-op");

    let defs = service::list_definitions(&fx.harness.registry, &fx.reader_ctx)
        .await
        .expect("list definitions");
    assert_eq!(defs.len(), 8);
    let fe = defs
        .iter()
        .find(|d| d.control_key == "failed-execution")
        .expect("failed-execution def");
    assert_eq!(fe.version, 1);
    assert_eq!(fe.severity, "CRITICAL");
    assert_eq!(fe.policy_revision, 1);
}
