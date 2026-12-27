//! K01 real-Postgres proofs for the banking import lane (handoff §12.1,
//! §12.2, §25 acceptance): staged statement parsing (CSV + OFX/QFX),
//! deterministic source-row identity, idempotent re-import by claim,
//! ambiguous equal-value rows preserved for human review as WorkItems,
//! malformed rows surfaced (never dropped), staged-parse vs commit
//! separation, concurrent imports of one source linearizing, and the
//! hard rule that a committed bank line NEVER posts a journal.
//!
//! Same `#[path]`-include technique as `finance_workflow.rs` — the module
//! files resolve `crate::` references through the shims below, so the
//! bytes under test are identical to the post-wiring build. The tenant
//! DDL is `include_str!`'d by `banking/ddl.rs`, byte-identical to the
//! proposed tenant_template migration.
//!
//! No sleeps: races use `RaceGate`.

mod common;
mod finance_harness;

use std::future::Future;
use std::pin::Pin;

// ---- crate-path shims for the #[path]-included module files --------------
mod db {
    pub use core_lib::db::*;
}
mod errors {
    pub use core_lib::errors::*;
}
mod media {
    pub use core_lib::media::*;
}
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
    pub mod jobs {
        pub use core_lib::finance::jobs::*;
    }
    pub mod evidence {
        pub use core_lib::finance::evidence::*;
    }
    pub mod workflow {
        pub use core_lib::finance::workflow::*;
    }
    #[allow(unused_imports)]
    pub mod banking {
        pub use crate::accounts;
        pub use crate::commit;
        pub use crate::ddl;
        pub use crate::digest;
        pub use crate::error;
        pub use crate::imports;
        pub use crate::mapping;
        pub use crate::parsers;
        pub use crate::rowutil;
        pub use crate::service;
        pub use crate::types;
    }
}

#[allow(dead_code)]
#[path = "../../src/finance/banking/accounts.rs"]
pub mod accounts;
#[allow(dead_code)]
#[path = "../../src/finance/banking/commit.rs"]
pub mod commit;
#[allow(dead_code)]
#[path = "../../src/finance/banking/ddl.rs"]
pub mod ddl;
#[allow(dead_code)]
#[path = "../../src/finance/banking/digest.rs"]
pub mod digest;
#[allow(dead_code)]
#[path = "../../src/finance/banking/error.rs"]
pub mod error;
#[allow(dead_code)]
#[path = "../../src/finance/banking/imports.rs"]
pub mod imports;
#[allow(dead_code)]
#[path = "../../src/finance/banking/mapping.rs"]
pub mod mapping;
#[allow(dead_code)]
#[path = "../../src/finance/banking/parsers/mod.rs"]
pub mod parsers;
#[allow(dead_code)]
#[path = "../../src/finance/banking/rowutil.rs"]
pub mod rowutil;
#[allow(dead_code)]
#[path = "../../src/finance/banking/service.rs"]
pub mod service;
// Not path-included: its unit tests need proptest, like the trigger hook's.
pub mod rules {
    pub use core_lib::finance::banking::rules::*;
}
// The trigger hook is not path-included: its unit tests need proptest, which
// this crate does not depend on, and the bytes under test are the same.
pub mod triggers {
    pub use core_lib::finance::banking::triggers::*;
}
#[allow(dead_code)]
#[path = "../../src/finance/banking/types.rs"]
pub mod types;
// Not path-included: it needs `quick-xml`, which this crate does not depend on.
pub mod xml {
    pub use core_lib::finance::banking::xml::*;
}

// C01's DDL — `bank_accounts.party_id` references `parties`.
#[allow(dead_code)]
#[path = "../../src/finance/commercial/master_data/ddl.rs"]
mod commercial_ddl;

use sea_orm::{ConnectionTrait, DatabaseTransaction, Statement};
use uuid::Uuid;

use core_lib::finance::commands::types::CommandReceipt;
use core_lib::finance::commands::uow::Execution;
use core_lib::finance::jobs::ClaimSpec;
use core_lib::finance::{authorization, context, identity};
use core_lib::workspaces::OWNER_SCOPES;
use finance_harness::barriers::RaceGate;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};

use types::{
    AccountStatus, BankAccountSpec, BankAccountUpdateSpec, Connector, ImportSourceKind,
    ImportStageSpec, PostingRole,
};

fn skip() -> bool {
    common::docker_tests_disabled()
}

// ---------------------------------------------------------------------------
// fixture — pool tenant, catalog + two members (owner with bank:import,
// auditor without), entity + book, every DDL layer the module touches plus
// C01's (party FK) and banking's own.
// ---------------------------------------------------------------------------

struct Fx {
    harness: FinanceHarness,
    tenant: TenantFixture,
    entity_ctx: authorization::ResolvedExecutionContext,
    auditor_ctx: authorization::ResolvedExecutionContext,
}

const AUDITOR_SCOPES: &[&str] = &["ledger:read", "workspace:read"];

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
    let auditor = Uuid::new_v4();
    catalog_insert_user(&harness, owner).await;
    catalog_insert_user(&harness, auditor).await;
    catalog_assign(
        &harness,
        owner,
        tenant.tenant_id,
        "COMPANY_OWNER",
        &scopes_sql(OWNER_SCOPES),
    )
    .await;
    catalog_assign(
        &harness,
        auditor,
        tenant.tenant_id,
        "EXTERNAL_AUDITOR",
        &scopes_sql(AUDITOR_SCOPES),
    )
    .await;

    let mapped = identity::map_existing_tenant(&harness.registry, tenant.tenant_id)
        .await
        .expect("map tenant");
    identity::grant_entity_membership(
        &harness.registry,
        owner,
        mapped.entity_id,
        auditor,
        "EXTERNAL_AUDITOR",
        &AUDITOR_SCOPES
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>(),
    )
    .await
    .expect("grant auditor membership");

    let ht = harness.begin_tx(&tenant).await;
    let _book = context::provision_primary_book(&ht.tx, mapped.entity_id, "GL", "General ledger")
        .await
        .expect("primary book");
    ht.exec(core_lib::finance::commands::ddl::TENANT_DDL)
        .await
        .expect("commands ddl");
    ht.exec(core_lib::finance::jobs::ddl::JOBS_TENANT_DDL)
        .await
        .expect("jobs ddl");
    ht.exec(core_lib::finance::evidence::ddl::TENANT_DDL)
        .await
        .expect("evidence ddl");
    ht.exec(core_lib::finance::workflow::ddl::WORKFLOW_TENANT_DDL)
        .await
        .expect("workflow ddl");
    ht.exec(commercial_ddl::TENANT_DDL)
        .await
        .expect("commercial ddl");
    ht.exec(ddl::TENANT_DDL).await.expect("banking ddl");
    ht.commit().await.expect("fixture ddl commit");

    let entity_ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&owner.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: None,
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("entity ctx");
    let auditor_ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&auditor.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: None,
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("auditor ctx");

    Some(Fx {
        harness,
        tenant,
        entity_ctx,
        auditor_ctx,
    })
}

async fn catalog_insert_user(h: &FinanceHarness, user: Uuid) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@banking.test','!external-auth','','') \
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

async fn count_rows(fx: &Fx, table: &str, extra_where: &str) -> i64 {
    let pool = fx.harness.pool_conn().await;
    let row = pool
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT COUNT(*)::text AS n FROM {} {extra_where}",
                fx.tenant.table(table)
            ),
        ))
        .await
        .expect("count")
        .expect("row");
    row.try_get::<String>("", "n").unwrap().parse().unwrap()
}

async fn query_value(fx: &Fx, sql: &str) -> Option<String> {
    let pool = fx.harness.pool_conn().await;
    pool.query_one(Statement::from_string(
        sea_orm::DbBackend::Postgres,
        sql.to_string(),
    ))
    .await
    .expect("query")
    .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
}

async fn query_json(fx: &Fx, sql: &str) -> Option<serde_json::Value> {
    query_value(fx, sql)
        .await
        .and_then(|s| serde_json::from_str(&s).ok())
}

type TxFut<'c, T> = Pin<Box<dyn Future<Output = Result<T, error::BankingError>> + Send + 'c>>;

#[allow(dead_code)]
async fn scoped_tx<T, F>(fx: &Fx, f: F) -> Result<T, error::BankingError>
where
    T: 'static,
    F: for<'c> FnOnce(&'c DatabaseTransaction) -> TxFut<'c, T>,
{
    fx.harness.scoped(&fx.tenant, f).await
}

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

/// What a command came to, without the record it is about: the logs of these
/// tests are public.
fn outcome(receipt: &CommandReceipt) -> (&str, Option<&str>) {
    (receipt.state.as_str(), receipt.error_code.as_deref())
}

fn committed(exec: &Result<Execution, error::BankingError>) -> serde_json::Value {
    let exec = exec.as_ref().expect("execution");
    let Execution::Committed { receipt, .. } = exec else {
        panic!("expected a new command, got a replay");
    };
    assert_eq!(outcome(receipt), ("SUCCEEDED", None));
    receipt.result.clone().expect("result json")
}

#[allow(dead_code)]
fn denied(exec: &Result<Execution, error::BankingError>, code: &str) -> serde_json::Value {
    let exec = exec.as_ref().expect("execution");
    let Execution::Committed { receipt, .. } = exec else {
        panic!("expected committed, got {exec:?}");
    };
    assert_eq!(receipt.state.as_str(), "DENIED", "{receipt:?}");
    assert_eq!(receipt.error_code.as_deref(), Some(code), "{receipt:?}");
    receipt.result.clone().expect("result json")
}

fn is_replay(exec: &Result<Execution, error::BankingError>) -> bool {
    matches!(exec, Ok(Execution::Replay { .. }))
}

fn err_code(exec: &Result<Execution, error::BankingError>) -> String {
    exec.as_ref().expect_err("err").code().to_string()
}

fn account_spec(key: &str, connector: Connector) -> BankAccountSpec {
    BankAccountSpec {
        account_key: key.to_string(),
        display_name: format!("Operating {key}"),
        institution: Some("Chase".to_string()),
        currency: "USD".to_string(),
        external_ref_masked: "****1234".to_string(),
        connector,
        posting_role: PostingRole::Ledger,
        ledger_account_id: None,
        clearing_account_id: None,
        party_id: None,
    }
}

async fn open_account(
    fx: &Fx,
    key: &str,
    connector: Connector,
) -> Result<Execution, error::BankingError> {
    service::open_bank_account(
        &fx.harness.registry,
        &fx.entity_ctx,
        key,
        account_spec(key, connector),
    )
    .await
}

fn account_id_of(exec: &Result<Execution, error::BankingError>) -> Uuid {
    committed(exec)["bank_account_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap()
}

fn import_id_of(exec: &Result<Execution, error::BankingError>) -> Uuid {
    committed(exec)["import_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap()
}

fn csv_mapping() -> serde_json::Value {
    serde_json::json!({
        "encoding": "utf-8",
        "delimiter": ",",
        "has_header": true,
        "date_format": "%Y-%m-%d",
        "decimal_separator": ".",
        "columns": {
            "booking_date": "Date",
            "value_date": "ValueDate",
            "amount": "Amount",
            "currency": "Currency",
            "description": "Description",
            "payee": "Payee",
            "reference": "Reference",
            "provider_ref": "TxnId"
        },
        "amount_mode": "SIGNED",
        "sign_rule": {"negative_is_debit": true},
        "currency_default": "USD",
        "timezone": "UTC"
    })
}

fn csv_statement() -> &'static str {
    "Date,ValueDate,Amount,Currency,Description,Payee,Reference,TxnId,Unused\n\
     2026-09-01,2026-09-01,125.50,USD,Office supplies,Staples,INV-1001,TXN-001,x\n\
     2026-09-02,2026-09-02,-40.00,USD,Bank fee,Chase,FEE-SEPT,TXN-002,x\n\
     2026-09-03,2026-09-03,1200.00,USD,Client payment,Acme Corp,PMT-88,TXN-003,x\n"
}

fn ofx_statement() -> &'static str {
    "OFXHEADER:100\nDATA:OFXSGML\nVERSION:102\n\n<OFX>\n\
     <BANKMSGSRSV1><STMTTRNRS><STMTRS><CURDEF>USD\n\
     <BANKTRANLIST>\n\
     <STMTTRN><TRNTYPE>CREDIT<DTPOSTED>20260901<DTAVAIL>20260901<TRNAMT>125.50<FITID>TXN-001<NAME>Staples<MEMO>Office supplies</STMTTRN>\n\
     <STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20260902<DTAVAIL>20260902<TRNAMT>-40.00<FITID>TXN-002<NAME>Chase<MEMO>Bank fee</STMTTRN>\n\
     <STMTTRN><TRNTYPE>CREDIT<DTPOSTED>20260903<DTAVAIL>20260903<TRNAMT>1200.00<FITID>TXN-003<NAME>Acme Corp<MEMO>Client payment</STMTTRN>\n\
     </BANKTRANLIST>\n</STMTRS></STMTTRNRS></BANKMSGSRSV1></OFX>\n"
}

fn stage_spec(account_id: Uuid, content: &str, name: &str) -> ImportStageSpec {
    ImportStageSpec {
        bank_account_id: account_id,
        source_kind: ImportSourceKind::Csv,
        source_name: name.to_string(),
        content: content.as_bytes().to_vec(),
        parser_name: "csv".to_string(),
        parser_version: 1,
        mapping: csv_mapping(),
        review: false,
    }
}

fn ofx_stage_spec(account_id: Uuid, content: &str, name: &str) -> ImportStageSpec {
    ImportStageSpec {
        bank_account_id: account_id,
        source_kind: ImportSourceKind::Ofx,
        source_name: name.to_string(),
        content: content.as_bytes().to_vec(),
        parser_name: "ofx".to_string(),
        parser_version: 1,
        mapping: serde_json::json!({}),
        review: false,
    }
}

async fn stage(
    fx: &Fx,
    key: &str,
    spec: ImportStageSpec,
) -> Result<Execution, error::BankingError> {
    service::stage_import(&fx.harness.registry, &fx.entity_ctx, key, spec, None, None).await
}

async fn parse(fx: &Fx, key: &str, import_id: Uuid) -> Result<Execution, error::BankingError> {
    service::parse_import(&fx.harness.registry, &fx.entity_ctx, key, import_id).await
}

async fn commit(fx: &Fx, key: &str, import_id: Uuid) -> Result<Execution, error::BankingError> {
    service::commit_import(&fx.harness.registry, &fx.entity_ctx, key, import_id).await
}

fn claim_spec(worker: &str) -> ClaimSpec {
    ClaimSpec {
        worker: worker.to_string(),
        limit: 16,
        lease_ms: 60_000,
        max_inflight: 8,
    }
}

async fn drive(fx: &Fx, worker: &str) -> Vec<types::ImportRun> {
    service::run_imports_once(&fx.harness.registry, &fx.entity_ctx, &claim_spec(worker))
        .await
        .expect("run imports")
}

/// Full pipeline: stage → drive the import job (parse + commit inside).
async fn stage_and_drive(
    fx: &Fx,
    key: &str,
    spec: ImportStageSpec,
) -> (Uuid, Vec<types::ImportRun>) {
    let exec = stage(fx, key, spec).await;
    let import_id = import_id_of(&exec);
    let runs = drive(fx, "k01-worker").await;
    (import_id, runs)
}

// ---------------------------------------------------------------------------
// bank accounts
// ---------------------------------------------------------------------------

/// Open persists the account; replaying the same idempotency key replays the
/// receipt; a different payload under the same key is IDEMPOTENCY_CONFLICT;
/// the same account_key under a different key adopts-or-conflicts.
#[tokio::test]
async fn bank_account_open_replays_and_conflicts() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k01_acct").await else {
        return;
    };

    let exec = open_account(&fx, "acct-main", Connector::Csv).await;
    let account_id = account_id_of(&exec);
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT status::text AS v FROM {} WHERE bank_account_id = '{account_id}'",
                fx.tenant.table("bank_accounts")
            )
        )
        .await
        .as_deref(),
        Some("ACTIVE")
    );

    // Same key + same payload → replay, same receipt identity.
    let again = open_account(&fx, "acct-main", Connector::Csv).await;
    assert!(is_replay(&again), "the same key and payload replay");

    // Same key + different payload → IDEMPOTENCY_CONFLICT.
    let mut spec = account_spec("acct-main", Connector::Csv);
    spec.display_name = "Tampered".to_string();
    let conflict =
        service::open_bank_account(&fx.harness.registry, &fx.entity_ctx, "acct-main", spec).await;
    assert_eq!(err_code(&conflict), "IDEMPOTENCY_CONFLICT");

    // Different key, same account_key, same material → adopt (dedupe), not
    // a second row.
    let adopt = service::open_bank_account(
        &fx.harness.registry,
        &fx.entity_ctx,
        "acct-main-2",
        account_spec("acct-main", Connector::Csv),
    )
    .await;
    let adopt_r = committed(&adopt);
    assert_eq!(adopt_r["deduplicated"], serde_json::json!(true));
    assert_eq!(
        count_rows(&fx, "bank_accounts", "WHERE account_key = 'acct-main'").await,
        1
    );

    // Different key, same account_key, DIFFERENT material → conflict.
    let mut divergent = account_spec("acct-main", Connector::Csv);
    divergent.institution = Some("Other Bank".to_string());
    let err = service::open_bank_account(
        &fx.harness.registry,
        &fx.entity_ctx,
        "acct-main-3",
        divergent,
    )
    .await;
    assert_eq!(err_code(&err), "IDEMPOTENCY_CONFLICT");
}

/// Capability gate: EXTERNAL_AUDITOR (no `bank:import`) cannot open an
/// account or stage an import — denied before the UoW writes.
#[tokio::test]
async fn banking_commands_require_bank_import_capability() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k01_cap").await else {
        return;
    };

    let exec = service::open_bank_account(
        &fx.harness.registry,
        &fx.auditor_ctx,
        "cap-deny",
        account_spec("cap-deny", Connector::Csv),
    )
    .await;
    assert_eq!(err_code(&exec), "FORBIDDEN");

    let spec = stage_spec(Uuid::new_v4(), csv_statement(), "cap.csv");
    let exec = service::stage_import(
        &fx.harness.registry,
        &fx.auditor_ctx,
        "cap-stage",
        spec,
        None,
        None,
    )
    .await;
    assert_eq!(err_code(&exec), "FORBIDDEN", "{exec:?}");

    let runs = service::run_imports_once(
        &fx.harness.registry,
        &fx.auditor_ctx,
        &claim_spec("auditor"),
    )
    .await;
    assert!(
        matches!(runs, Err(ref e) if e.code() == "FORBIDDEN"),
        "{runs:?}"
    );
}

// ---------------------------------------------------------------------------
// import pipeline
// ---------------------------------------------------------------------------

/// Staged-parse vs commit separation (§12.1): stage records the import and
/// stores raw bytes; parse normalizes staged rows WITHOUT creating bank
/// lines; only commit writes `bank_statement_lines`. Import status walks
/// STAGED → PARSED → COMMITTED.
#[tokio::test]
async fn staged_parse_commit_are_separate_phases() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k01_phases").await else {
        return;
    };
    let account_id = account_id_of(&open_account(&fx, "ph-acct", Connector::Csv).await);

    let stage_exec = stage(
        &fx,
        "ph-stage",
        stage_spec(account_id, csv_statement(), "p.csv"),
    )
    .await;
    let import_id = import_id_of(&stage_exec);
    let staged = committed(&stage_exec);
    assert_eq!(staged["status"], serde_json::json!("STAGED"));
    assert_eq!(staged["deduplicated"], serde_json::json!(false));

    // Provenance: raw content + parser pinned + evidence registered.
    let sha = staged["source_sha256"].as_str().unwrap();
    assert_eq!(sha.len(), 64);
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT parser_name || ':' || parser_version::text AS v FROM {} \
                 WHERE import_id = '{import_id}'",
                fx.tenant.table("bank_imports")
            )
        )
        .await
        .as_deref(),
        Some("csv:1")
    );
    let evidence_id = query_value(
        &fx,
        &format!(
            "SELECT evidence_id::text AS v FROM {} WHERE import_id = '{import_id}'",
            fx.tenant.table("bank_imports")
        ),
    )
    .await
    .expect("import carries evidence provenance");
    assert_eq!(
        count_rows(
            &fx,
            "evidence_objects",
            &format!("WHERE evidence_id = '{evidence_id}'")
        )
        .await,
        1
    );
    assert_eq!(
        count_rows(
            &fx,
            "bank_imports",
            &format!("WHERE import_id = '{import_id}'")
        )
        .await,
        1
    );

    // Parse: staged rows appear, NO bank lines.
    let parse_exec = parse(&fx, "ph-parse", import_id).await;
    let parsed = committed(&parse_exec);
    assert_eq!(parsed["status"], serde_json::json!("PARSED"));
    assert_eq!(parsed["parsed"], serde_json::json!(3));
    assert_eq!(parsed["malformed"], serde_json::json!(0));
    assert_eq!(
        count_rows(
            &fx,
            "bank_import_rows",
            &format!("WHERE import_id = '{import_id}'")
        )
        .await,
        3
    );
    assert_eq!(count_rows(&fx, "bank_statement_lines", "").await, 0_i64);

    // Commit: lines land.
    let commit_exec = commit(&fx, "ph-commit", import_id).await;
    let committed_r = committed(&commit_exec);
    assert_eq!(committed_r["status"], serde_json::json!("COMMITTED"));
    assert_eq!(committed_r["committed"], serde_json::json!(3));
    assert_eq!(committed_r["deduplicated"], serde_json::json!(0));
    assert_eq!(
        count_rows(
            &fx,
            "bank_statement_lines",
            &format!("WHERE import_id = '{import_id}'")
        )
        .await,
        3
    );
}

/// Re-import of the same source dedupes by claim — the second stage returns
/// the same import (deduplicated), re-driving produces zero new lines, and
/// the job dedupe keeps one job per import.
#[tokio::test]
async fn reimport_same_source_does_not_duplicate() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k01_reimp").await else {
        return;
    };
    let account_id = account_id_of(&open_account(&fx, "re-acct", Connector::Csv).await);

    let (import_id, runs) = stage_and_drive(
        &fx,
        "re-stage",
        stage_spec(account_id, csv_statement(), "s.csv"),
    )
    .await;
    assert!(!runs.is_empty(), "import job must have been claimed");
    assert!(runs.iter().all(|r| r.succeeded), "{runs:?}");
    assert_eq!(count_rows(&fx, "bank_statement_lines", "").await, 3_i64);

    // Re-stage the identical file under a NEW command key → same import
    // resolves (deduplicated claim), no new import row, no new job.
    let again = stage(
        &fx,
        "re-stage-2",
        stage_spec(account_id, csv_statement(), "s.csv"),
    )
    .await;
    let r = committed(&again);
    assert_eq!(r["import_id"].as_str().unwrap(), import_id.to_string());
    assert_eq!(r["deduplicated"], serde_json::json!(true));
    assert_eq!(count_rows(&fx, "bank_imports", "").await, 1_i64);
    assert_eq!(
        count_rows(&fx, "jobs", "WHERE handler = 'banking.import.process'").await,
        1
    );

    // Re-driving claims nothing new (job already SUCCEEDED) and no new
    // lines appear — total stays 3.
    let runs2 = drive(&fx, "k01-worker").await;
    assert!(runs2.is_empty(), "{runs2:?}");
    assert_eq!(count_rows(&fx, "bank_statement_lines", "").await, 3_i64);

    // Forced re-parse/re-commit through direct commands is also idempotent:
    // staged-row + line claims absorb the duplicates.
    let parse2 = parse(&fx, "re-parse", import_id).await;
    committed(&parse2);
    let commit2 = commit(&fx, "re-commit", import_id).await;
    let c = committed(&commit2);
    assert_eq!(c["committed"], serde_json::json!(0));
    assert_eq!(c["deduplicated"], serde_json::json!(3));
    assert_eq!(count_rows(&fx, "bank_statement_lines", "").await, 3_i64);
}

/// Two different source files carrying equal-value rows (same
/// date+amount+currency+direction, different provenance) are BOTH committed
/// and BOTH flagged ambiguous — never silently deleted — and one WorkItem
/// per fingerprint lists the colliding lines for human review.
#[tokio::test]
async fn ambiguous_equal_value_rows_preserved() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k01_amb").await else {
        return;
    };
    let account_id = account_id_of(&open_account(&fx, "amb-acct", Connector::Csv).await);

    let file_a = "Date,ValueDate,Amount,Currency,Description,Payee,Reference,TxnId\n\
                  2026-09-05,2026-09-05,500.00,USD,Deposit A,Bank,REF-A,A-1\n\
                  2026-09-06,2026-09-06,75.25,USD,Other,X,REF-A2,A-2\n";
    let file_b = "Date,ValueDate,Amount,Currency,Description,Payee,Reference,TxnId\n\
                  2026-09-05,2026-09-05,500.00,USD,Deposit A (dup),Bank,REF-B,B-1\n";

    let (imp_a, runs_a) =
        stage_and_drive(&fx, "amb-a", stage_spec(account_id, file_a, "a.csv")).await;
    assert!(runs_a.iter().all(|r| r.succeeded), "{runs_a:?}");
    let (imp_b, runs_b) =
        stage_and_drive(&fx, "amb-b", stage_spec(account_id, file_b, "b.csv")).await;
    assert!(runs_b.iter().all(|r| r.succeeded), "{runs_b:?}");
    assert_ne!(imp_a, imp_b);

    // All three rows committed — the colliding row is preserved, not
    // deleted. Total lines = 3 (2 from A + 1 from B).
    assert_eq!(count_rows(&fx, "bank_statement_lines", "").await, 3_i64);

    // Both colliding lines are flagged ambiguous.
    assert_eq!(
        count_rows(&fx, "bank_statement_lines", "WHERE ambiguous = TRUE").await,
        2
    );

    // Exactly one WorkItem for the ambiguity fingerprint, listing both
    // line ids for adjudication.
    let items = query_json(
        &fx,
        &format!(
            "SELECT safe_parameters::text AS v FROM {} \
             WHERE item_type = 'bank.line.ambiguous'",
            fx.tenant.table("work_items")
        ),
    )
    .await
    .expect("ambiguous work item");
    let line_ids = items["line_ids"].as_array().expect("line_ids");
    assert_eq!(line_ids.len(), 2, "{items}");
    assert_eq!(
        count_rows(&fx, "work_items", "WHERE item_type = 'bank.line.ambiguous'").await,
        1
    );

    // Non-colliding row is NOT ambiguous.
    assert_eq!(
        count_rows(
            &fx,
            "bank_statement_lines",
            "WHERE ambiguous = FALSE AND provider_ref = 'A-2'"
        )
        .await,
        1
    );
}

/// Malformed rows are VISIBLE (staged row carries parse_error + raw
/// content, the import's stats + WorkItem surface them) and never block
/// the good rows: the import still parses and commits the well-formed
/// subset.
#[tokio::test]
async fn malformed_rows_surface_and_import_continues() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k01_mal").await else {
        return;
    };
    let account_id = account_id_of(&open_account(&fx, "mal-acct", Connector::Csv).await);

    let bad = "Date,ValueDate,Amount,Currency,Description,Payee,Reference,TxnId,Unused\n\
               2026-09-01,2026-09-01,125.50,USD,Good one,A,X1,M-1,u\n\
               NOT-A-DATE,2026-09-01,22.00,USD,Bad date,B,X2,M-2,u\n\
               2026-09-03,2026-09-03,NOT-A-NUMBER,USD,Bad amount,C,X3,M-3,u\n\
               2026-09-04,2026-09-04,88.00,USD,Good two,D,X4,M-4,u\n";
    let stage_exec = stage(&fx, "mal-stage", stage_spec(account_id, bad, "bad.csv")).await;
    let import_id = import_id_of(&stage_exec);

    let parse_exec = parse(&fx, "mal-parse", import_id).await;
    let parsed = committed(&parse_exec);
    assert_eq!(parsed["parsed"], serde_json::json!(2));
    assert_eq!(parsed["malformed"], serde_json::json!(2));

    // Every malformed row is individually visible: staged row keeps the
    // raw content + the specific parse error; status = MALFORMED.
    assert_eq!(
        count_rows(
            &fx,
            "bank_import_rows",
            &format!("WHERE import_id = '{import_id}' AND status = 'MALFORMED'")
        )
        .await,
        2
    );
    let err = query_value(
        &fx,
        &format!(
            "SELECT parse_error AS v FROM {} \
             WHERE import_id = '{import_id}' AND status = 'MALFORMED' ORDER BY row_index LIMIT 1",
            fx.tenant.table("bank_import_rows")
        ),
    )
    .await
    .expect("malformed rows carry parse_error");
    assert!(!err.is_empty());
    let raw = query_value(
        &fx,
        &format!(
            "SELECT raw->>'line' AS v FROM {} \
             WHERE import_id = '{import_id}' AND status = 'MALFORMED' ORDER BY row_index LIMIT 1",
            fx.tenant.table("bank_import_rows")
        ),
    )
    .await
    .expect("malformed rows carry raw content");
    assert!(raw.contains("NOT-A-DATE"), "{raw}");

    // Nothing is raised for anyone yet: a person may still cancel this import.
    let raised = "WHERE item_type IN \
                  ('bank.import.row_malformed', 'bank.import.unmapped_fields')";
    assert_eq!(count_rows(&fx, "work_items", raised).await, 0);

    // The unmapped column (Unused) is visible as an assumption.
    let assumptions = query_value(
        &fx,
        &format!(
            "SELECT assumptions::text AS v FROM {} WHERE import_id = '{import_id}'",
            fx.tenant.table("bank_imports")
        ),
    )
    .await
    .expect("import carries assumptions");
    assert!(assumptions.contains("Unused"), "{assumptions}");

    // Commit lands only the well-formed rows; the malformed stay staged.
    let commit_exec = commit(&fx, "mal-commit", import_id).await;
    let c = committed(&commit_exec);
    assert_eq!(c["committed"], serde_json::json!(2));
    assert_eq!(c["malformed"], serde_json::json!(2));
    assert_eq!(count_rows(&fx, "bank_statement_lines", "").await, 2_i64);

    // The commit raises one WorkItem per unreadable row and one for the
    // columns nothing was mapped to.
    for (item_type, expected) in [
        ("bank.import.row_malformed", 2),
        ("bank.import.unmapped_fields", 1),
    ] {
        assert_eq!(
            count_rows(
                &fx,
                "work_items",
                &format!("WHERE item_type = '{item_type}'")
            )
            .await,
            expected,
            "{item_type}"
        );
    }
}

/// CSV and OFX encodings of the SAME logical statement normalize to
/// identical staged rows (dates, amounts, currency, direction, payee,
/// provider_ref) — the parser boundary is format-independent.
#[tokio::test]
async fn csv_and_ofx_parse_equivalent_statement() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k01_equiv").await else {
        return;
    };
    let account_id = account_id_of(&open_account(&fx, "eq-acct", Connector::Csv).await);

    let csv_exec = stage(
        &fx,
        "eq-csv",
        stage_spec(account_id, csv_statement(), "s.csv"),
    )
    .await;
    let csv_import = import_id_of(&csv_exec);
    committed(&parse(&fx, "eq-csv-p", csv_import).await);

    let ofx_exec = stage(
        &fx,
        "eq-ofx",
        ofx_stage_spec(account_id, ofx_statement(), "s.ofx"),
    )
    .await;
    let ofx_import = import_id_of(&ofx_exec);
    committed(&parse(&fx, "eq-ofx-p", ofx_import).await);

    for import_id in [csv_import, ofx_import] {
        let rows = format!(
            "SELECT row_index, booking_date::text AS bd, value_date::text AS vd, \
             amount::text AS amt, currency, direction, description, payee, provider_ref \
             FROM {} WHERE import_id = '{import_id}' ORDER BY row_index",
            fx.tenant.table("bank_import_rows")
        );
        let pool = fx.harness.pool_conn().await;
        let all = pool
            .query_all(Statement::from_string(sea_orm::DbBackend::Postgres, rows))
            .await
            .expect("rows");
        assert_eq!(all.len(), 3);
        for (i, r) in all.iter().enumerate() {
            let bd: String = r.try_get("", "bd").unwrap();
            let amt: String = r.try_get("", "amt").unwrap();
            let direction: String = r.try_get("", "direction").unwrap();
            let provider_ref: String = r.try_get("", "provider_ref").unwrap();
            let expected = [
                ("2026-09-01", "125.5000", "CREDIT", "TXN-001"),
                ("2026-09-02", "40.0000", "DEBIT", "TXN-002"),
                ("2026-09-03", "1200.0000", "CREDIT", "TXN-003"),
            ];
            assert_eq!(
                (
                    bd.as_str(),
                    amt.as_str(),
                    direction.as_str(),
                    provider_ref.as_str()
                ),
                (expected[i].0, expected[i].1, expected[i].2, expected[i].3),
                "import {import_id} row {i}"
            );
            let vd: String = r.try_get("", "vd").unwrap();
            assert_eq!(vd, expected[i].0);
            let cur: String = r.try_get("", "currency").unwrap();
            assert_eq!(cur, "USD");
        }
    }
}

/// QFX is OFX 1.x SGML — same parser, same normalized rows; the OFX 2.x
/// XML variant parses under parser `ofx` version 2.
#[tokio::test]
async fn qfx_and_ofx_xml_variants_parse() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k01_qfx").await else {
        return;
    };
    let account_id = account_id_of(&open_account(&fx, "qfx-acct", Connector::Ofx).await);

    // QFX source_kind routes to the SGML parser.
    let mut spec = ofx_stage_spec(account_id, ofx_statement(), "s.qfx");
    spec.source_kind = ImportSourceKind::Qfx;
    let exec = stage(&fx, "qfx-stage", spec).await;
    let import_id = import_id_of(&exec);
    let parsed = committed(&parse(&fx, "qfx-parse", import_id).await);
    assert_eq!(parsed["parsed"], serde_json::json!(3));

    // OFX 2.x (XML): closed tags, same logical rows.
    let xml = "<?xml version=\"1.0\"?>\n<OFX><BANKMSGSRSV1><STMTTRNRS><STMTRS>\
               <CURDEF>USD</CURDEF><BANKTRANLIST>\
               <STMTTRN><TRNTYPE>CREDIT</TRNTYPE><DTPOSTED>20260901</DTPOSTED>\
               <TRNAMT>125.50</TRNAMT><FITID>TXN-001</FITID><NAME>Staples</NAME>\
               <MEMO>Office supplies</MEMO></STMTTRN>\
               </BANKTRANLIST></STMTRS></STMTTRNRS></BANKMSGSRSV1></OFX>";
    let mut xml_spec = ofx_stage_spec(account_id, xml, "s2.ofx");
    xml_spec.parser_version = 2;
    let exec = stage(&fx, "xml-stage", xml_spec).await;
    let xml_import = import_id_of(&exec);
    let parsed = committed(&parse(&fx, "xml-parse", xml_import).await);
    assert_eq!(parsed["parsed"], serde_json::json!(1));

    // Unknown parser is rejected at stage — pinned, never guessed.
    let mut bad_spec = ofx_stage_spec(account_id, "x", "s.bogus");
    bad_spec.parser_name = "qfx-internal".to_string();
    let err = stage(&fx, "bogus-stage", bad_spec).await;
    assert_eq!(err_code(&err), "FORBIDDEN", "{err:?}");
}

/// Concurrent stages of the same source linearize on the import claim —
/// every caller succeeds with the SAME import_id, exactly one import row
/// and one job exist, and the pipeline yields each line exactly once.
#[tokio::test]
async fn concurrent_imports_of_same_source_linearize() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k01_race").await else {
        return;
    };
    let account_id = account_id_of(&open_account(&fx, "race-acct", Connector::Csv).await);

    let gate = RaceGate::new(4);
    let mut handles = Vec::new();
    for i in 0..4 {
        let g = gate.clone();
        let registry = fx.harness.registry.clone();
        let ctx = fx.entity_ctx.clone();
        let spec = stage_spec(account_id, csv_statement(), "race.csv");
        let key = format!("race-stage-{i}");
        handles.push(tokio::spawn(async move {
            g.wait().await;
            service::stage_import(&registry, &ctx, &key, spec, None, None).await
        }));
    }
    let mut import_ids = Vec::new();
    for h in handles {
        let exec = h.await.unwrap();
        import_ids.push(import_id_of(&exec));
    }
    assert!(
        import_ids.iter().all(|id| *id == import_ids[0]),
        "{import_ids:?}"
    );
    assert_eq!(count_rows(&fx, "bank_imports", "").await, 1_i64);
    assert_eq!(
        count_rows(&fx, "jobs", "WHERE handler = 'banking.import.process'").await,
        1
    );

    let runs = drive(&fx, "k01-worker").await;
    assert!(runs.iter().all(|r| r.succeeded), "{runs:?}");
    assert_eq!(count_rows(&fx, "bank_statement_lines", "").await, 3_i64);
}

/// Import ≠ posting (hard rule): the full pipeline writes NO journals —
/// the posting tables are never touched by this lane (they don't even
/// exist in this fixture) and every committed line is QUEUED for the
/// reconciliation stage (K02/K03), nothing more.
#[tokio::test]
async fn import_commit_never_posts() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k01_nopost").await else {
        return;
    };
    let account_id = account_id_of(&open_account(&fx, "np-acct", Connector::Csv).await);
    let (_import_id, runs) = stage_and_drive(
        &fx,
        "np-stage",
        stage_spec(account_id, csv_statement(), "np.csv"),
    )
    .await;
    assert!(runs.iter().all(|r| r.succeeded), "{runs:?}");
    assert_eq!(count_rows(&fx, "bank_statement_lines", "").await, 3_i64);

    // A commit cannot have posted — the journal table stays empty.
    let posted = query_value(
        &fx,
        &format!(
            "SELECT COUNT(*)::text AS v FROM {}",
            fx.tenant.table("book_journals")
        ),
    )
    .await
    .unwrap();
    assert_eq!(posted, "0", "banking lane must not touch posting tables");

    // Lines sit QUEUED for reconciliation — matching/posting is K02/K03.
    assert_eq!(
        count_rows(&fx, "bank_statement_lines", "WHERE recon_status = 'QUEUED'").await,
        3
    );
}

/// Commit under a different command key is claim-deduped per line — no
/// new lines; replaying the SAME key replays the original receipt.
#[tokio::test]
async fn commit_replay_and_claim_dedupe() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k01_idem").await else {
        return;
    };
    let account_id = account_id_of(&open_account(&fx, "idem-acct", Connector::Csv).await);
    let stage_exec = stage(
        &fx,
        "idem-stage",
        stage_spec(account_id, csv_statement(), "i.csv"),
    )
    .await;
    let import_id = import_id_of(&stage_exec);
    committed(&parse(&fx, "idem-parse", import_id).await);

    let c1 = commit(&fx, "idem-commit", import_id).await;
    assert_eq!(committed(&c1)["committed"], serde_json::json!(3));
    let replay = commit(&fx, "idem-commit", import_id).await;
    assert!(is_replay(&replay), "{replay:?}");

    let c2 = commit(&fx, "idem-commit-2", import_id).await;
    let r = committed(&c2);
    assert_eq!(r["committed"], serde_json::json!(0));
    assert_eq!(r["deduplicated"], serde_json::json!(3));
    assert_eq!(count_rows(&fx, "bank_statement_lines", "").await, 3_i64);
}

/// Closing an account rejects subsequent imports; reopening is not
/// supported (ACTIVE → CLOSED only), version-gated like C01.
#[tokio::test]
async fn closed_account_rejects_imports() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k01_close").await else {
        return;
    };
    let account_id = account_id_of(&open_account(&fx, "close-acct", Connector::Csv).await);

    let upd = service::update_bank_account(
        &fx.harness.registry,
        &fx.entity_ctx,
        "close-1",
        BankAccountUpdateSpec {
            bank_account_id: account_id,
            expected_version: 1,
            display_name: None,
            institution: None,
            ledger_account_id: None,
            clearing_account_id: None,
            party_id: None,
            status: Some(AccountStatus::Closed),
        },
    )
    .await;
    committed(&upd);

    let exec = stage(
        &fx,
        "closed-stage",
        stage_spec(account_id, csv_statement(), "closed.csv"),
    )
    .await;
    assert_eq!(err_code(&exec), "FORBIDDEN", "{exec:?}");

    // Stale expected_version → VERSION_CONFLICT.
    let stale = service::update_bank_account(
        &fx.harness.registry,
        &fx.entity_ctx,
        "close-2",
        BankAccountUpdateSpec {
            bank_account_id: account_id,
            expected_version: 1,
            display_name: Some("Rename".to_string()),
            institution: None,
            ledger_account_id: None,
            clearing_account_id: None,
            party_id: None,
            status: None,
        },
    )
    .await;
    assert_eq!(err_code(&stale), "VERSION_CONFLICT");
}

/// The stage envelope echoes the import contract (account, source hash,
/// parser pin, mapping) but never the raw content — MAX_PAYLOAD_BYTES
/// proof against fat files riding the command payload.
#[tokio::test]
async fn stage_payload_is_bounded_and_content_hashed() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k01_bound").await else {
        return;
    };
    let account_id = account_id_of(&open_account(&fx, "b-acct", Connector::Csv).await);

    // ~200KB statement — far over MAX_PAYLOAD_BYTES (64KB) yet stages fine:
    // the payload carries the sha256 + byte count, not the bytes.
    let mut big = String::from(csv_statement());
    for i in 0..3000 {
        big.push_str(&format!(
            "2026-09-{:02},2026-09-{:02},{}.00,USD,Row {i},P,R-{i},BIG-{i}\n",
            (i % 28) + 1,
            (i % 28) + 1,
            10 + (i % 90)
        ));
    }
    assert!(big.len() > 64 * 1024);
    let exec = stage(&fx, "big-stage", stage_spec(account_id, &big, "big.csv")).await;
    let r = committed(&exec);
    assert_eq!(r["content_bytes"], serde_json::json!(big.len() as i64));
    let import_id = import_id_of(&exec);

    // Payload on the receipt stays under the 64KB envelope bound.
    let payload_len = query_value(
        &fx,
        &format!(
            "SELECT octet_length(result::text)::text AS v FROM {} \
             WHERE command_id IN (SELECT staged_command_id FROM {} WHERE import_id = '{import_id}')",
            fx.tenant.table("command_receipts"),
            fx.tenant.table("bank_imports"),
        ),
    )
    .await
    .and_then(|s| s.parse::<i64>().ok())
    .expect("receipt payload length");
    assert!(payload_len < 64 * 1024, "{payload_len}");

    let runs = drive(&fx, "k01-worker").await;
    assert!(runs.iter().all(|r| r.succeeded), "{runs:?}");
    assert_eq!(
        count_rows(
            &fx,
            "bank_statement_lines",
            &format!("WHERE import_id = '{import_id}'")
        )
        .await,
        3003
    );
}

/// An import that produces ONLY malformed rows still completes its
/// lifecycle (PARSED → COMMITTED with zero lines) — no hang, no silent
/// skip; the malformed rows and the assumptions stay visible.
#[tokio::test]
async fn all_malformed_import_completes_with_zero_lines() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k01_allmal").await else {
        return;
    };
    let account_id = account_id_of(&open_account(&fx, "am-acct", Connector::Csv).await);

    let bad = "Date,ValueDate,Amount,Currency,Description,Payee,Reference,TxnId\n\
               ,,,,,,,\n\
               not-a-date,not-a-date,x,USD,bad,,,\n";
    let stage_exec = stage(&fx, "am-stage", stage_spec(account_id, bad, "am.csv")).await;
    let import_id = import_id_of(&stage_exec);
    committed(&parse(&fx, "am-parse", import_id).await);
    let c = committed(&commit(&fx, "am-commit", import_id).await);
    assert_eq!(c["committed"], serde_json::json!(0));
    assert_eq!(c["malformed"], serde_json::json!(2));
    assert_eq!(c["status"], serde_json::json!("COMMITTED"));
    assert_eq!(count_rows(&fx, "bank_statement_lines", "").await, 0_i64);
}

// ---------------------------------------------------------------------------
// Phase 2c-6: the bank-import trigger (requirement 4.2). A commit that lands
// new lines offers the workspace's active trigger one `agent.run` job, in the
// commit's own transaction; nothing else does.
// ---------------------------------------------------------------------------

/// The bank-import trigger turned on by the owner, with a daily cap.
async fn turn_on_bank_trigger(fx: &Fx, daily_cap: i64) -> serde_json::Value {
    use core_lib::finance::copilot::enterprise::{
        activate_automation, register_automation, trigger_profile, ActionKind, ApprovalMode,
        NewAutomation, Trigger,
    };
    let trigger = Trigger::BankImportCommitted;
    let new = NewAutomation {
        name: "bank imports".to_string(),
        profile_id: trigger_profile(trigger).to_string(),
        worker_principal_id: None,
        book_id: None,
        schedule_kind: trigger.schedule_kind(),
        schedule: serde_json::json!({}),
        action_kind: ActionKind::AgentRun,
        action: serde_json::json!({"trigger": trigger.as_str(), "daily_cap": daily_cap}),
        approval_mode: ApprovalMode::Required,
        max_runs: 100,
    };
    let registered = register_automation(
        &fx.harness.registry,
        &fx.entity_ctx,
        "bank-trigger-register",
        &new,
    )
    .await
    .expect("register the trigger");
    let row = |exec: &Execution| match exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt
            .result
            .as_ref()
            .expect("receipt result")["automation"]
            .clone(),
    };
    let row = row(&registered);
    let activated = activate_automation(
        &fx.harness.registry,
        &fx.entity_ctx,
        "bank-trigger-activate",
        row["automation_id"].as_str().unwrap().parse().unwrap(),
        row["row_version"].as_i64().unwrap(),
    )
    .await
    .expect("activate the trigger");
    let active = match &activated {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => {
            receipt.result.as_ref().expect("receipt result")["automation"].clone()
        }
    };
    assert_eq!(active["state"], "ACTIVE");
    active
}

async fn agent_run_jobs(fx: &Fx) -> i64 {
    count_rows(fx, "jobs", "WHERE handler = 'agent.run'").await
}

fn statement_with_marker(marker: &str) -> String {
    csv_statement().replace(",x\n", &format!(",{marker}\n"))
}

#[tokio::test]
async fn a_commit_that_lands_lines_queues_one_bank_run_and_a_replay_queues_none() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k01_trig_one").await else {
        return;
    };
    let trigger = turn_on_bank_trigger(&fx, 5).await;
    let account_id = account_id_of(&open_account(&fx, "trig-acct", Connector::Csv).await);

    // The import job parses and commits: three new lines, one run.
    let (import_id, runs) = stage_and_drive(
        &fx,
        "trig-stage",
        stage_spec(account_id, csv_statement(), "t.csv"),
    )
    .await;
    assert!(runs.iter().all(|r| r.succeeded), "{runs:?}");
    assert_eq!(count_rows(&fx, "bank_statement_lines", "").await, 3_i64);
    assert_eq!(agent_run_jobs(&fx).await, 1);

    let job = query_json(
        &fx,
        &format!(
            "SELECT json_build_object('input', input, 'dedupe_key', dedupe_key, \
             'state', state)::text AS v FROM {} WHERE handler = 'agent.run'",
            fx.tenant.table("jobs")
        ),
    )
    .await
    .expect("the agent.run job");
    assert_eq!(
        job["dedupe_key"],
        format!("agent.run:bank_import:{import_id}")
    );
    assert_eq!(
        job["input"],
        serde_json::json!({
            "automation_id": trigger["automation_id"],
            "kind": "BANK_IMPORT_COMMITTED",
            "import_id": import_id.to_string(),
        })
    );
    assert_eq!(job["state"], "QUEUED");
    let spent = query_value(
        &fx,
        &format!(
            "SELECT runs_count::text AS v FROM {} WHERE state = 'ACTIVE'",
            fx.tenant.table("agent_automations")
        ),
    )
    .await;
    assert_eq!(spent.as_deref(), Some("1"));

    // The same command key replays the recorded receipt: the closure never
    // runs again, so nothing is queued or spent.
    let replay = commit(
        &fx,
        &digest::commit_command_key(&import_id),
        import_id,
    )
    .await;
    assert!(is_replay(&replay), "{replay:?}");
    // Another key commits again but every row is already committed.
    let again = committed(&commit(&fx, "trig-commit-again", import_id).await);
    assert_eq!(again["committed"], serde_json::json!(0));
    assert_eq!(again["deduplicated"], serde_json::json!(3));
    // Driving the lane again claims nothing.
    assert!(drive(&fx, "k01-worker").await.is_empty());

    assert_eq!(agent_run_jobs(&fx).await, 1);
    let spent = query_value(
        &fx,
        &format!(
            "SELECT runs_count::text AS v FROM {} WHERE state = 'ACTIVE'",
            fx.tenant.table("agent_automations")
        ),
    )
    .await;
    assert_eq!(spent.as_deref(), Some("1"));
    // Proposing only: the import wrote bank lines and nothing else.
    assert_eq!(count_rows(&fx, "book_journals", "").await, 0_i64);
}

#[tokio::test]
async fn a_commit_with_no_new_lines_queues_no_bank_run() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k01_trig_zero").await else {
        return;
    };
    turn_on_bank_trigger(&fx, 5).await;
    let account_id = account_id_of(&open_account(&fx, "zero-acct", Connector::Csv).await);

    // A first import lands three lines and queues its run.
    let (_, runs) = stage_and_drive(
        &fx,
        "zero-stage-1",
        stage_spec(account_id, &statement_with_marker("x"), "a.csv"),
    )
    .await;
    assert!(runs.iter().all(|r| r.succeeded), "{runs:?}");
    assert_eq!(agent_run_jobs(&fx).await, 1);

    // A second file carrying the same provider references lands nothing new:
    // another import, every row deduplicated, no run and no budget spent.
    let (second, runs) = stage_and_drive(
        &fx,
        "zero-stage-2",
        stage_spec(account_id, &statement_with_marker("y"), "b.csv"),
    )
    .await;
    assert!(runs.iter().all(|r| r.succeeded), "{runs:?}");
    assert_eq!(count_rows(&fx, "bank_imports", "").await, 2_i64);
    assert_eq!(count_rows(&fx, "bank_statement_lines", "").await, 3_i64);
    assert_eq!(agent_run_jobs(&fx).await, 1);
    assert_eq!(
        count_rows(
            &fx,
            "jobs",
            &format!(
                "WHERE dedupe_key = 'agent.run:bank_import:{second}'"
            )
        )
        .await,
        0
    );

    // An import of nothing but malformed rows lands no line either.
    let bad = "Date,ValueDate,Amount,Currency,Description,Payee,Reference,TxnId\n\
               ,,,,,,,\n";
    let stage_exec = stage(&fx, "zero-bad", stage_spec(account_id, bad, "bad.csv")).await;
    let bad_id = import_id_of(&stage_exec);
    committed(&parse(&fx, "zero-bad-parse", bad_id).await);
    let c = committed(&commit(&fx, "zero-bad-commit", bad_id).await);
    assert_eq!(c["committed"], serde_json::json!(0));
    assert_eq!(agent_run_jobs(&fx).await, 1);
}

#[tokio::test]
async fn without_an_active_bank_trigger_a_commit_queues_nothing() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k01_trig_none").await else {
        return;
    };
    let account_id = account_id_of(&open_account(&fx, "none-acct", Connector::Csv).await);

    // No trigger at all: the old behaviour.
    let (_, runs) = stage_and_drive(
        &fx,
        "none-stage",
        stage_spec(account_id, &statement_with_marker("x"), "n.csv"),
    )
    .await;
    assert!(runs.iter().all(|r| r.succeeded), "{runs:?}");
    assert_eq!(count_rows(&fx, "bank_statement_lines", "").await, 3_i64);
    assert_eq!(agent_run_jobs(&fx).await, 0);

    // A trigger registered but never turned on (NEEDS_REVIEW), then a trigger
    // paused after being on: neither is offered the event.
    use core_lib::finance::copilot::enterprise::suspend_automation;
    let active = turn_on_bank_trigger(&fx, 5).await;
    suspend_automation(
        &fx.harness.registry,
        &fx.entity_ctx,
        "none-suspend",
        active["automation_id"].as_str().unwrap().parse().unwrap(),
        active["row_version"].as_i64().unwrap(),
    )
    .await
    .expect("suspend");
    let (_, runs) = stage_and_drive(
        &fx,
        "none-stage-2",
        stage_spec(
            account_id,
            &statement_with_marker("z").replace("TXN-00", "TXN-10"),
            "n2.csv",
        ),
    )
    .await;
    assert!(runs.iter().all(|r| r.succeeded), "{runs:?}");
    assert_eq!(count_rows(&fx, "bank_statement_lines", "").await, 6_i64);
    assert_eq!(agent_run_jobs(&fx).await, 0);
}

#[tokio::test]
async fn the_daily_cap_bounds_bank_runs_and_never_blocks_the_import() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k01_trig_cap").await else {
        return;
    };
    turn_on_bank_trigger(&fx, 1).await;
    let account_id = account_id_of(&open_account(&fx, "cap-acct", Connector::Csv).await);

    let (_, runs) = stage_and_drive(
        &fx,
        "cap-stage-1",
        stage_spec(account_id, &statement_with_marker("x"), "c1.csv"),
    )
    .await;
    assert!(runs.iter().all(|r| r.succeeded), "{runs:?}");
    // A different statement (new provider references) on the same day: its
    // commit lands lines, the day's cap of one is spent, so no second run and
    // the import still commits.
    let (_, runs) = stage_and_drive(
        &fx,
        "cap-stage-2",
        stage_spec(
            account_id,
            &statement_with_marker("y").replace("TXN-00", "TXN-20"),
            "c2.csv",
        ),
    )
    .await;
    assert!(runs.iter().all(|r| r.succeeded), "{runs:?}");
    assert_eq!(count_rows(&fx, "bank_statement_lines", "").await, 6_i64);
    assert_eq!(agent_run_jobs(&fx).await, 1);
    let refused = count_rows(
        &fx,
        "command_audit_events",
        "WHERE operation = 'agent.run.admit' AND error_code = 'OVER_DAILY_CAP'",
    )
    .await;
    assert_eq!(refused, 1);
}

#[tokio::test]
async fn the_public_commit_command_queues_the_bank_run_too() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k01_trig_pub").await else {
        return;
    };
    turn_on_bank_trigger(&fx, 5).await;
    let account_id = account_id_of(&open_account(&fx, "pub-acct", Connector::Csv).await);
    let stage_exec = stage(
        &fx,
        "pub-stage",
        stage_spec(account_id, csv_statement(), "p.csv"),
    )
    .await;
    let import_id = import_id_of(&stage_exec);
    committed(&parse(&fx, "pub-parse", import_id).await);
    assert_eq!(agent_run_jobs(&fx).await, 0, "parsing queues nothing");

    let first = committed(&commit(&fx, "pub-commit", import_id).await);
    assert_eq!(first["committed"], serde_json::json!(3));
    assert_eq!(agent_run_jobs(&fx).await, 1);
    assert_eq!(
        count_rows(
            &fx,
            "jobs",
            &format!("WHERE dedupe_key = 'agent.run:bank_import:{import_id}'")
        )
        .await,
        1
    );

    // The staged import's own job then finds every row committed: no second run.
    let runs = drive(&fx, "k01-worker").await;
    assert!(runs.iter().all(|r| r.succeeded), "{runs:?}");
    assert_eq!(agent_run_jobs(&fx).await, 1);
}
