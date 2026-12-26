//! K03 real-Postgres proofs for the reconciliation service (handoff §12,
//! §25): sessions bind one bank account + statement window + asserted
//! balances; matches carry proposed→confirmed→committed lifecycle where
//! commit books money ONLY through the C05 settlements commands inside
//! the same `uow::execute` transaction; produced payments are claimed by
//! the bank line's source identity so a re-run can never book a second
//! money event; adjustments post through the normal journal path with
//! their own evidence; undo of a committed match is a reversal, never a
//! delete; close-out requires every in-window line resolved and the
//! balance tie proven; a backdated line committed into a closed window
//! marks the session STALE.
//!
//! `#[path]`-include of the module's own `mod.rs` — identical bytes to
//! the post-wiring build (`super::` resolves under `service`, `crate::`
//! through the shims). The tenant DDL the tests apply is the same
//! byte-identical `service::ddl::TENANT_DDL` proposed for the
//! tenant_template migration.
//!
//! No sleeps: races use `RaceGate`.

mod common;
mod finance_harness;

use std::collections::BTreeSet;
use std::sync::Arc;

// ---- crate-path shims for the #[path]-included module ---------------------
mod db {
    pub use core_lib::db::*;
}
mod errors {
    pub use core_lib::errors::*;
}
mod render {
    pub use core_lib::render::*;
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
    pub mod workflow {
        pub use core_lib::finance::workflow::*;
    }
    pub mod commercial {
        pub mod documents {
            pub use core_lib::finance::commercial::documents::*;
        }
    }
    pub mod settlements {
        pub use core_lib::finance::settlements::*;
    }
    pub mod reconciliation {
        pub mod engine {
            pub use core_lib::finance::reconciliation::engine::*;
        }
        #[allow(unused_imports)]
        pub mod service {
            pub use crate::service::*;
        }
    }
}

#[allow(dead_code)]
#[path = "../../src/finance/reconciliation/service/mod.rs"]
pub mod service;

/// K01's tenant DDL — `banking::ddl` is private in core_lib, so the test
/// crate includes the module file directly (same technique as
/// finance_bank_import.rs).
#[allow(dead_code)]
#[path = "../../src/finance/banking/ddl.rs"]
pub mod banking_ddl;

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, Statement};
use uuid::Uuid;

use core_lib::finance::banking::service as bank;
use core_lib::finance::banking::types as bty;
use core_lib::finance::commands::uow::Execution;
use core_lib::finance::commercial::documents::service as docs;
use core_lib::finance::commercial::documents::types as dty;
use core_lib::finance::jobs::ClaimSpec;
use core_lib::finance::settlements::service as settlements;
use core_lib::finance::settlements::types as sty;
use core_lib::finance::{authorization, context, identity};
use core_lib::workspaces::OWNER_SCOPES;
use finance_harness::barriers::RaceGate;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};

use service::api as recon;
use service::digest;
use service::error::ReconError;
use service::types::*;

use core_lib::finance::reconciliation::engine::policy::TolerancePolicy;
use core_lib::finance::reconciliation::engine::types::MatchRule;

fn skip() -> bool {
    common::docker_tests_disabled()
}

const POST_DATE: &str = "2026-06-15";
const AR_CONTROL: &str = "1200";
const AP_CONTROL: &str = "2100";
const REVENUE: &str = "4000";
const EXPENSE: &str = "5000";
const TAX_PAYABLE: &str = "2300";
const TAX_RECEIVABLE: &str = "1400";
const CUSTOMER_ADVANCE: &str = "2200";
const VENDOR_ADVANCE: &str = "1500";

// The reconciliation window and its committed statement lines:
//   +120.00 customer payment (matches the 120.0000 invoice)
//   -40.00 bank fee (FEE adjustment against EXPENSE)
//   +25.50 misc deposit (explicitly ignored)
//   -10.00 audit charge (parked as a WorkItem)
// opening 500.0000 + 120.00 - 40.00 + 25.50 - 10.00 = closing 595.5000.
const WIN_START: &str = "2026-06-01";
const WIN_END: &str = "2026-06-30";
const OPENING: &str = "500.0000";
const CLOSING: &str = "595.5000";

// ---------------------------------------------------------------------------
// fixture — the C05 kernel stack + K01 banking + the K03 DDL under test; a
// CUSTOMER party, a VENDOR party, and a distinct approver principal.
// ---------------------------------------------------------------------------

struct Fx {
    harness: FinanceHarness,
    tenant: TenantFixture,
    entity_id: Uuid,
    book_id: Uuid,
    customer_id: Uuid,
    terms_id: Uuid,
    bank_gl_id: Uuid,
    expense_gl_id: Uuid,
    owner_ctx: authorization::ResolvedExecutionContext,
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
    catalog_insert_user(&harness, owner).await;
    catalog_assign(
        &harness,
        owner,
        tenant.tenant_id,
        "COMPANY_OWNER",
        &scopes_sql(&[OWNER_SCOPES, &["invoice:approve"]].concat()),
    )
    .await;

    let mapped = identity::map_existing_tenant(&harness.registry, tenant.tenant_id)
        .await
        .expect("map tenant");

    let ht = harness.begin_tx(&tenant).await;
    let book = context::provision_primary_book(&ht.tx, mapped.entity_id, "GL", "General ledger")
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
    ht.exec(core_lib::finance::commercial::master_data::TENANT_DDL)
        .await
        .expect("master_data ddl");
    ht.exec(core_lib::finance::posting::ddl::TENANT_DDL)
        .await
        .expect("posting ddl");
    ht.exec(core_lib::finance::commercial::documents::ddl::TENANT_DDL)
        .await
        .expect("documents ddl");
    ht.exec(core_lib::finance::receivables::ddl::TENANT_DDL)
        .await
        .expect("receivables ddl");
    ht.exec(core_lib::finance::payables::ddl::TENANT_DDL)
        .await
        .expect("payables ddl");
    ht.exec(core_lib::finance::settlements::ddl::TENANT_DDL)
        .await
        .expect("settlements ddl");
    ht.exec(banking_ddl::TENANT_DDL).await.expect("banking ddl");
    // The K03 bytes-under-test — same file as the proposed migration.
    ht.exec(service::ddl::TENANT_DDL)
        .await
        .expect("reconciliation ddl");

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
    for (seq, name, start, end) in [
        (6, "2026-06", "2026-06-01", "2026-07-01"),
        (7, "2026-07", "2026-07-01", "2026-08-01"),
    ] {
        context::create_fiscal_period(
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
    }

    ht.exec(
        "INSERT INTO chart_of_accounts \
         (account_number, account_name, account_type, current_balance, is_active) \
         VALUES \
         ('1000','Operating bank','ASSET',0,true), \
         ('1200','Accounts receivable','ASSET',0,true), \
         ('1500','Vendor advances','ASSET',0,true), \
         ('2100','Accounts payable','LIABILITY',0,true), \
         ('2200','Customer deposits','LIABILITY',0,true), \
         ('2300','Tax payable','LIABILITY',0,true), \
         ('1400','Tax receivable','ASSET',0,true), \
         ('4000','Revenue','REVENUE',0,true), \
         ('5000','Expense','EXPENSE',0,true), \
         ('9990','Suspense','ASSET',0,true)",
    )
    .await
    .expect("chart seed");

    // §11.5: a configured TEST_PROFILE tax — deliberately synthetic, never a
    // statutory rate.
    ht.exec(
        "INSERT INTO tax_codes (code, name, jurisdiction, inclusive, components, is_active) \
         VALUES \
         ('TEST_PROFILE','Test profile 20','US',false,'[{\"name\":\"TP\",\"rate\":\"20\",\"account_number\":\"2300\"}]',true)",
    )
    .await
    .expect("tax codes seed");

    let cmd = Uuid::new_v4();
    let customer_id = Uuid::new_v4();
    for (pid, name, role) in [(customer_id, "Customer Corp", "CUSTOMER")] {
        ht.exec(&format!(
            "INSERT INTO parties (party_id, entity_id, display_name, party_kind, \
             created_command_id, created_by_kind, created_by_id) \
             VALUES ('{pid}', '{}', '{name}', 'ORGANIZATION', '{cmd}', 'USER', '{owner}')",
            mapped.entity_id
        ))
        .await
        .expect("party seed");
        ht.exec(&format!(
            "INSERT INTO party_roles (party_role_id, entity_id, party_id, role, opened_command_id) \
             VALUES ('{}', '{}', '{pid}', '{role}', '{cmd}')",
            Uuid::new_v4(),
            mapped.entity_id
        ))
        .await
        .expect("party role seed");
    }

    let terms_id = Uuid::new_v4();
    ht.exec(&format!(
        "INSERT INTO payment_terms (payment_terms_id, entity_id, code, label, due_days, \
         discount_percent, discount_days) \
         VALUES ('{terms_id}', '{}', 'N30', 'Net 30', 30, '2.500000', 10)",
        mapped.entity_id
    ))
    .await
    .expect("payment terms seed");

    let bank_gl_id: Uuid = ht
        .tx
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            "SELECT id::text AS v FROM chart_of_accounts WHERE account_number = '1000'".to_string(),
        ))
        .await
        .expect("bank account lookup")
        .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
        .and_then(|s| Uuid::parse_str(&s).ok())
        .expect("bank account row");
    let expense_gl_id: Uuid = ht
        .tx
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            "SELECT id::text AS v FROM chart_of_accounts WHERE account_number = '5000'".to_string(),
        ))
        .await
        .expect("expense account lookup")
        .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
        .and_then(|s| Uuid::parse_str(&s).ok())
        .expect("expense account row");
    ht.commit().await.expect("fixture commit");

    let pool2 = harness.pool_conn().await;
    for (role, account_number) in [
        ("AR_CONTROL", AR_CONTROL),
        ("AP_CONTROL", AP_CONTROL),
        ("REVENUE_DEFAULT", REVENUE),
        ("EXPENSE_DEFAULT", EXPENSE),
        ("TAX_PAYABLE", TAX_PAYABLE),
        ("TAX_RECEIVABLE", TAX_RECEIVABLE),
        ("CUSTOMER_ADVANCE", CUSTOMER_ADVANCE),
        ("VENDOR_ADVANCE", VENDOR_ADVANCE),
    ] {
        pool2
            .execute_unprepared(&format!(
                "INSERT INTO {} (account_role_mapping_id, entity_id, book_id, account_role, \
                 account_id) \
                 SELECT '{}', '{}', '{}', '{role}', id FROM {} \
                 WHERE account_number = '{account_number}'",
                tenant.table("account_role_mappings"),
                Uuid::new_v4(),
                mapped.entity_id,
                book.id,
                tenant.table("chart_of_accounts"),
            ))
            .await
            .expect("role mapping");
    }

    let owner_ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&owner.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: Some(book.id),
            correlation_id: Some("corr-k03".into()),
            causation_id: None,
        },
    )
    .await
    .expect("owner ctx");

    // An active INVOICE series — `issue_document` refuses without one.
    docs::upsert_series(
        &harness.registry,
        &owner_ctx,
        "s-inv",
        dty::SeriesUpsertSpec {
            kind: dty::DocumentKind::Invoice,
            code: "INV".into(),
            label: "INV series".into(),
            prefix: "INV-2026-".into(),
            fiscal_profile: dty::FiscalProfile::Strict,
            numbering_scope: dty::NumberingScope::Continuous,
            next_number_start: 1,
            requires_approval: false,
            is_active: true,
        },
    )
    .await
    .expect("invoice series");

    Some(Fx {
        harness,
        tenant,
        entity_id: mapped.entity_id,
        book_id: book.id,
        customer_id,
        terms_id,
        bank_gl_id,
        expense_gl_id,
        owner_ctx,
    })
}

async fn catalog_insert_user(h: &FinanceHarness, user: Uuid) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@recon.test','!external-auth','','') \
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

// ---------------------------------------------------------------------------
// query + receipt helpers
// ---------------------------------------------------------------------------

async fn query_value(fx: &Fx, sql: &str) -> Option<String> {
    fx.harness
        .pool_conn()
        .await
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            sql.to_string(),
        ))
        .await
        .expect("query")
        .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
}

async fn count_where(fx: &Fx, table: &str, w: &str) -> i64 {
    query_value(
        fx,
        &format!(
            "SELECT COUNT(*)::text AS v FROM {} {w}",
            fx.tenant.table(table)
        ),
    )
    .await
    .and_then(|s| s.parse().ok())
    .unwrap_or(-1)
}

fn committed(exec: &Result<Execution, ReconError>) -> serde_json::Value {
    let exec = exec.as_ref().expect("execution");
    let receipt = match exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
    receipt.result.clone().expect("result json")
}

fn committed_settlement(
    exec: &Result<Execution, core_lib::finance::settlements::error::SettlementError>,
) -> serde_json::Value {
    let exec = exec.as_ref().expect("execution");
    let receipt = match exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
    receipt.result.clone().expect("result json")
}

fn committed_doc(
    exec: Result<Execution, core_lib::finance::commercial::documents::error::DocumentError>,
) -> serde_json::Value {
    let exec = exec.as_ref().expect("execution");
    let receipt = match exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
    receipt.result.clone().expect("result json")
}

fn err(exec: &Result<Execution, ReconError>) -> ReconError {
    exec.as_ref().expect_err("must fail").clone()
}

fn session_id_of(r: &serde_json::Value) -> Uuid {
    r["session_id"].as_str().unwrap().parse().unwrap()
}

// ---------------------------------------------------------------------------
// spec builders + command helpers
// ---------------------------------------------------------------------------

fn post_date() -> context::AccountingDate {
    context::AccountingDate::parse(POST_DATE).unwrap()
}

fn adate(s: &str) -> context::AccountingDate {
    context::AccountingDate::parse(s).unwrap()
}

fn money(s: &str) -> Decimal {
    Decimal::from_str_exact(s).unwrap()
}

/// The standard statement-window policy — a generous date window so the
/// 06-15 line pairs the 06-15-posted invoice due 30d out; exact-amount
/// 1:1 + partials + grouped rules enabled.
fn std_policy() -> TolerancePolicy {
    TolerancePolicy::new(
        "std",
        "1",
        Decimal::ZERO,
        30,
        64,
        8,
        16,
        10_000,
        BTreeSet::from([
            MatchRule::OneToOne,
            MatchRule::PartialOneToOne,
            MatchRule::OneToMany,
            MatchRule::ManyToOne,
        ]),
    )
    .expect("policy")
}

fn open_spec(_fx: &Fx, bank_account_id: Uuid) -> OpenSessionSpec {
    OpenSessionSpec {
        bank_account_id,
        window_start: adate(WIN_START),
        window_end: adate(WIN_END),
        opening_balance: money(OPENING),
        closing_balance: money(CLOSING),
        statement_reference: Some("STMT-2026-06".into()),
    }
}

async fn open_session(fx: &Fx, key: &str, spec: OpenSessionSpec) -> Result<Execution, ReconError> {
    recon::open_session(&fx.harness.registry, &fx.owner_ctx, key, spec).await
}

async fn generate(fx: &Fx, key: &str, session_id: Uuid) -> Result<Execution, ReconError> {
    recon::generate_candidates_command(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        GenerateSpec {
            session_id,
            policy: std_policy(),
        },
    )
    .await
}

async fn confirm(fx: &Fx, key: &str, match_id: Uuid) -> Result<Execution, ReconError> {
    recon::confirm_match(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        ConfirmSpec {
            match_id,
            expected_version: None,
        },
    )
    .await
}

async fn commit_match(fx: &Fx, key: &str, match_id: Uuid) -> Result<Execution, ReconError> {
    recon::commit_match(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        CommitSpec {
            match_id,
            expected_version: None,
            accounting_date: Some(post_date()),
        },
    )
    .await
}

async fn reverse_match(fx: &Fx, key: &str, match_id: Uuid) -> Result<Execution, ReconError> {
    recon::reverse_match(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        ReverseSpec {
            match_id,
            expected_version: None,
            accounting_date: post_date(),
        },
    )
    .await
}

async fn ignore_line(
    fx: &Fx,
    key: &str,
    session_id: Uuid,
    bank_line_id: Uuid,
    reason: &str,
) -> Result<Execution, ReconError> {
    recon::ignore_line(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        IgnoreSpec {
            session_id,
            bank_line_id,
            reason: reason.to_string(),
        },
    )
    .await
}

async fn park_line(
    fx: &Fx,
    key: &str,
    session_id: Uuid,
    bank_line_id: Uuid,
) -> Result<Execution, ReconError> {
    recon::park_line(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        ParkSpec {
            session_id,
            bank_line_id,
            reason: Some("pending adjudication".into()),
        },
    )
    .await
}

async fn record_adjustment(
    fx: &Fx,
    key: &str,
    session_id: Uuid,
    bank_line_id: Uuid,
    classification: AdjustmentKind,
    reason: &str,
) -> Result<Execution, ReconError> {
    recon::record_adjustment(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        AdjustmentSpec {
            session_id,
            bank_line_id,
            classification,
            counterpart_account_id: fx.expense_gl_id,
            reason: reason.to_string(),
            evidence_id: None,
            approval_id: None,
            accounting_date: Some(post_date()),
        },
    )
    .await
}

async fn close_session(fx: &Fx, key: &str, session_id: Uuid) -> Result<Execution, ReconError> {
    recon::close_session(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        CloseSpec {
            session_id,
            expected_version: None,
        },
    )
    .await
}

// ---- banking (K01) helpers ------------------------------------------------

async fn open_account(fx: &Fx, key: &str) -> Uuid {
    let exec = bank::open_bank_account(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        bty::BankAccountSpec {
            account_key: key.to_string(),
            display_name: "Operating".into(),
            institution: Some("Chase".into()),
            currency: "USD".into(),
            external_ref_masked: "****1234".into(),
            connector: bty::Connector::Csv,
            posting_role: bty::PostingRole::Ledger,
            ledger_account_id: Some(fx.bank_gl_id),
            clearing_account_id: None,
            party_id: None,
        },
    )
    .await
    .expect("open bank account");
    let receipt = match &exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    let came_to = (receipt.state.as_str(), receipt.error_code.as_deref());
    assert_eq!(came_to, ("SUCCEEDED", None));
    receipt.result.as_ref().unwrap()["bank_account_id"]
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

/// The statement-window CSV: the four named in-window lines + one line
/// outside the window (2026-07-02 — belongs to the NEXT statement).
fn csv_statement() -> String {
    "Date,ValueDate,Amount,Currency,Description,Payee,Reference,TxnId\n\
     2026-06-15,2026-06-15,120.00,USD,Client payment,Customer Corp,INV-2001,TXN-100\n\
     2026-06-16,2026-06-16,-40.00,USD,Bank service fee,Chase,FEE-06,TXN-200\n\
     2026-06-17,2026-06-17,25.50,USD,Misc deposit,Unknown,MISC-1,TXN-300\n\
     2026-06-18,2026-06-18,-10.00,USD,Audit charge,Chase,AUDIT-1,TXN-400\n\
     2026-07-02,2026-07-02,77.00,USD,Next window,Other,NEXT-1,TXN-500\n"
        .to_string()
}

async fn stage_and_drive(fx: &Fx, key: &str, account_id: Uuid, content: &str) -> Uuid {
    let exec = bank::stage_import(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        bty::ImportStageSpec {
            bank_account_id: account_id,
            source_kind: bty::ImportSourceKind::Csv,
            source_name: format!("{key}.csv"),
            content: content.as_bytes().to_vec(),
            parser_name: "csv".into(),
            parser_version: 1,
            mapping: csv_mapping(),
            review: false,
        },
        None,
        None,
    )
    .await
    .expect("stage import");
    let receipt = match &exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
    let import_id: Uuid = receipt.result.as_ref().unwrap()["import_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let runs = bank::run_imports_once(
        &fx.harness.registry,
        &fx.owner_ctx,
        &ClaimSpec {
            worker: "k03-worker".into(),
            limit: 16,
            lease_ms: 60_000,
            max_inflight: 8,
        },
    )
    .await
    .expect("drive imports");
    assert!(runs.iter().all(|r| r.succeeded), "{runs:?}");
    import_id
}

async fn line_id_by_ref(fx: &Fx, reference: &str) -> Uuid {
    query_value(
        fx,
        &format!(
            "SELECT bank_line_id::text AS v FROM {} WHERE reference = '{reference}'",
            fx.tenant.table("bank_statement_lines")
        ),
    )
    .await
    .expect("line")
    .parse()
    .unwrap()
}

async fn source_row_key(fx: &Fx, bank_line_id: Uuid) -> String {
    query_value(
        fx,
        &format!(
            "SELECT source_row_key AS v FROM {} WHERE bank_line_id = '{bank_line_id}'",
            fx.tenant.table("bank_statement_lines")
        ),
    )
    .await
    .expect("line")
}

/// The PROPOSED single-line match covering this bank line — the exact
/// 1:1 pairing (subset/grouped proposals covering the same line are
/// excluded so the helper never picks a many-line candidate).
async fn match_for_line(fx: &Fx, bank_line_id: Uuid) -> Option<Uuid> {
    query_value(
        fx,
        &format!(
            "SELECT ml.match_id::text AS v FROM {} ml \
             JOIN {} m ON m.match_id = ml.match_id \
             WHERE ml.bank_line_id = '{bank_line_id}' \
               AND m.rule IN ('ONE_TO_ONE','PARTIAL_ONE_TO_ONE') \
               AND m.state = 'PROPOSED' \
             LIMIT 1",
            fx.tenant.table("recon_match_lines"),
            fx.tenant.table("recon_matches"),
        ),
    )
    .await
    .and_then(|s| s.parse().ok())
}

async fn match_row_field(fx: &Fx, match_id: Uuid, col: &str) -> Option<String> {
    query_value(
        fx,
        &format!(
            "SELECT {col}::text AS v FROM {} WHERE match_id = '{match_id}'",
            fx.tenant.table("recon_matches")
        ),
    )
    .await
}

async fn open_amount(fx: &Fx, open_item_id: Uuid) -> String {
    query_value(
        fx,
        &format!(
            "SELECT open_amount::text AS v FROM {} WHERE open_item_id = '{open_item_id}'",
            fx.tenant.table("ar_open_items")
        ),
    )
    .await
    .unwrap()
}

// ---- document/payment seed helpers (borrowed C05 recipe) -------------------

fn line_spec(desc: &str, qty: &str, price: &str, tax: Option<&str>) -> dty::DraftLineSpec {
    dty::DraftLineSpec {
        tax: Default::default(),
        catalog_item_id: None,
        description: desc.into(),
        quantity: qty.into(),
        unit_price: price.into(),
        uom_code: None,
        discount_percent: None,
        tax_code: tax.map(str::to_string),
        tax_mode: None,
        account_id: None,
        dimension_set_id: None,
        source_line_ref: None,
    }
}

fn invoice_spec(fx: &Fx, party: Uuid) -> dty::DraftSpec {
    dty::DraftSpec {
        tax: Default::default(),
        kind: dty::DocumentKind::Invoice,
        party_id: party,
        book_id: fx.book_id,
        series_id: None,
        currency: "USD".into(),
        payment_terms_id: Some(fx.terms_id),
        due_date: None,
        original_header_id: None,
        independent_credit_reason: None,
        doc_discount_percent: None,
        doc_discount_amount: None,
        memo: "test invoice".into(),
        source_channel: "API".into(),
        lines: vec![line_spec(
            "Consulting",
            "1.00000000",
            "100.00000000",
            Some("TEST_PROFILE"),
        )],
    }
}

/// Issue the §11.5 invoice → ar_open_item 120.0000 materializes through C03.
async fn issued_invoice_item(fx: &Fx, tag: &str) -> (Uuid, Uuid) {
    let exec = docs::draft_document(
        &fx.harness.registry,
        &fx.owner_ctx,
        &format!("d-{tag}"),
        invoice_spec(fx, fx.customer_id),
    )
    .await
    .expect("draft");
    let r = committed_doc(Ok(exec));
    let hid: Uuid = r["header_id"].as_str().unwrap().parse().unwrap();
    let v = r["row_version"].as_i64().unwrap();
    let exec = docs::issue_document(
        &fx.harness.registry,
        &fx.owner_ctx,
        &format!("i-{tag}"),
        dty::IssueSpec {
            header_id: hid,
            expected_version: v,
            series_id: None,
            book_id: Some(fx.book_id),
            accounting_date: post_date(),
            issue_date: None,
            approval_id: None,
            rate_version_id: None,
        },
    )
    .await
    .expect("issue");
    committed_doc(Ok(exec));
    let item_id: Uuid = query_value(
        fx,
        &format!(
            "SELECT open_item_id::text AS v FROM {} WHERE origin_header_id = '{hid}'",
            fx.tenant.table("ar_open_items")
        ),
    )
    .await
    .expect("ar open item")
    .parse()
    .unwrap();
    (hid, item_id)
}

// ===========================================================================
// sessions
// ===========================================================================

/// Open binds account+window+asserted balances, attaches the committed
/// in-window lines, and the deterministic identity replays byte-stable;
/// a same-identity open with different material is IDEMPOTENCY_CONFLICT;
/// a different window on the same account conflicts while a session is
/// OPEN; lines committed into the window later join on the next command.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn session_open_attaches_and_resumes() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k03_ses").await else {
        panic!("docker required");
    };
    let account = open_account(&fx, "acct-1").await;
    stage_and_drive(&fx, "imp-1", account, &csv_statement()).await;

    // 4 of the 5 imported lines fall inside the window.
    let r = committed(&open_session(&fx, "open-1", open_spec(&fx, account)).await);
    let session_id = session_id_of(&r);
    assert_eq!(r["status"].as_str().unwrap(), "OPEN");
    assert_eq!(r["currency"].as_str().unwrap(), "USD");
    assert_eq!(r["lines_total"].as_str().unwrap(), "4");
    assert_eq!(r["lines_resolved"].as_str().unwrap(), "0");
    assert_eq!(r["opening_balance"].as_str().unwrap(), OPENING);
    assert_eq!(r["closing_balance"].as_str().unwrap(), CLOSING);
    assert!(
        r["checkpoint_seq"]
            .as_str()
            .unwrap()
            .parse::<i64>()
            .unwrap()
            > 0
    );
    // Session identity is deterministic on (entity, account, window).
    assert_eq!(
        session_id,
        digest::session_identity(&fx.entity_id, &account, WIN_START, WIN_END)
    );

    // Identical re-open replays the open — same session, no new row.
    let r2 = committed(&open_session(&fx, "open-1b", open_spec(&fx, account)).await);
    assert_eq!(session_id_of(&r2), session_id);
    assert_eq!(count_where(&fx, "recon_sessions", "").await, 1);

    // Same identity, different asserted material → IDEMPOTENCY_CONFLICT.
    let mut drift = open_spec(&fx, account);
    drift.closing_balance = money("999.0000");
    let e = err(&open_session(&fx, "open-drift", drift).await);
    assert_eq!(e.code(), "IDEMPOTENCY_CONFLICT");

    // A different window on the same account conflicts while OPEN.
    let mut other = open_spec(&fx, account);
    other.window_start = adate("2026-07-01");
    other.window_end = adate("2026-07-31");
    let e2 = err(&open_session(&fx, "open-2", other).await);
    assert_eq!(e2.code(), "RETRYABLE_CONFLICT");

    // A bank line committed into the window AFTER open joins the session
    // at the next command — membership is a live claim.
    stage_and_drive(
        &fx,
        "imp-2",
        account,
        "Date,ValueDate,Amount,Currency,Description,Payee,Reference,TxnId\n\
         2026-06-20,2026-06-20,3.00,USD,Late line,Late,LATE-1,TXN-900\n",
    )
    .await;
    let g = committed(&generate(&fx, "gen-1", session_id).await);
    assert_eq!(g["left_subjects"].as_str().unwrap(), "5");
    assert_eq!(
        count_where(
            &fx,
            "recon_session_lines",
            &format!("WHERE session_id = '{session_id}'")
        )
        .await,
        5
    );
    // The out-of-window line never attaches.
    assert_eq!(
        count_where(
            &fx,
            "recon_session_lines",
            &format!("WHERE session_id = '{session_id}' AND booking_date = '2026-07-02'")
        )
        .await,
        0
    );
}

/// Two sessions on the same account conflict deterministically — the
/// account-row lock serializes the open, then the unique index /
/// account-check makes the loser a typed conflict. Proven with a
/// RaceGate (both opens release simultaneously).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_sessions_same_account_conflict() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k03_race").await else {
        panic!("docker required");
    };
    let account = open_account(&fx, "race-acct").await;
    stage_and_drive(&fx, "imp-1", account, &csv_statement()).await;

    // Sequential: the second open on the same account loses.
    let r = committed(&open_session(&fx, "open-a", open_spec(&fx, account)).await);
    let session_a = session_id_of(&r);
    let mut spec_b = open_spec(&fx, account);
    spec_b.window_start = adate("2026-07-01");
    spec_b.window_end = adate("2026-07-31");
    let e = err(&open_session(&fx, "open-b", spec_b.clone()).await);
    assert_eq!(e.code(), "RETRYABLE_CONFLICT");
    assert!(e.reason().contains("session_already_open"), "{e}");

    // Concurrent: both opens release at the barrier; exactly one wins.
    let gate = Arc::new(RaceGate::new(2));
    let mut handles = Vec::new();
    for (i, spec) in [open_spec(&fx, account), {
        let mut s = open_spec(&fx, account);
        s.window_start = adate("2026-05-01");
        s.window_end = adate("2026-05-31");
        s
    }]
    .into_iter()
    .enumerate()
    {
        let g = gate.clone();
        let reg = fx.harness.registry.clone();
        let ctx = fx.owner_ctx.clone();
        handles.push(tokio::spawn(async move {
            g.wait().await;
            recon::open_session(&reg, &ctx, &format!("race-{i}"), spec).await
        }));
    }
    let mut ok = 0usize;
    let mut conflicts = 0usize;
    for h in handles {
        match h.await.unwrap() {
            Ok(Execution::Committed { receipt, .. }) | Ok(Execution::Replay { receipt, .. }) => {
                assert_eq!(receipt.state.as_str(), "SUCCEEDED");
                ok += 1;
            }
            Err(e) => {
                assert!(
                    matches!(e.code(), "RETRYABLE_CONFLICT" | "VERSION_CONFLICT"),
                    "{e}"
                );
                conflicts += 1;
            }
        }
    }
    assert_eq!((ok, conflicts), (1, 1));
    // One OPEN session holds the account (the earlier winner stays).
    assert_eq!(
        count_where(&fx, "recon_sessions", "WHERE status = 'OPEN'").await,
        1
    );
    assert!(session_a != Uuid::nil());
}

// ===========================================================================
// match lifecycle + money path
// ===========================================================================

/// Generate → confirm → commit: the money side lands through C05 in the
/// same transaction — payment record claimed by the bank line's source
/// identity, the open item allocated, the bank line consumed, siblings
/// superseded, the session checkpointed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn match_commit_books_payment_and_allocates_in_one_tx() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k03_commit").await else {
        panic!("docker required");
    };
    let account = open_account(&fx, "acct-1").await;
    stage_and_drive(&fx, "imp-1", account, &csv_statement()).await;
    let (_invoice, item) = issued_invoice_item(&fx, "m1").await;

    let r = committed(&open_session(&fx, "open-1", open_spec(&fx, account)).await);
    let session_id = session_id_of(&r);
    let line_id = line_id_by_ref(&fx, "INV-2001").await;

    let g = committed(&generate(&fx, "gen-1", session_id).await);
    assert!(
        g["emitted"].as_str().unwrap().parse::<i64>().unwrap() >= 1,
        "{g}"
    );

    let match_id = match_for_line(&fx, line_id)
        .await
        .expect("proposal persisted");
    assert_eq!(
        match_row_field(&fx, match_id, "state").await.as_deref(),
        Some("PROPOSED")
    );
    assert_eq!(
        match_row_field(&fx, match_id, "policy_id").await.as_deref(),
        Some("std")
    );
    // The engine binds the producing principal + command id.
    assert!(match_row_field(&fx, match_id, "generated_command_id")
        .await
        .is_some());

    committed(&confirm(&fx, "conf-1", match_id).await);
    assert_eq!(
        match_row_field(&fx, match_id, "state").await.as_deref(),
        Some("CONFIRMED")
    );

    let c = committed(&commit_match(&fx, "commit-1", match_id).await);
    assert_eq!(c["state"].as_str().unwrap(), "COMMITTED");
    let payment_id: Uuid = c["produced"]["payments"][0]["payment_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let journal_id: Uuid = c["produced"]["payments"][0]["journal_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    // Money landed through the settlements lane: one payment record
    // claimed by the bank line's source identity, item fully allocated.
    assert_eq!(count_where(&fx, "payment_records", "").await, 1);
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT provider || '|' || source_event_id AS v FROM {} \
                 WHERE payment_id = '{payment_id}'",
                fx.tenant.table("payment_source_events")
            ),
        )
        .await
        .unwrap()
        .split('|')
        .next()
        .unwrap(),
        "bank.statement_line"
    );
    assert_eq!(open_amount(&fx, item).await, "0.0000");
    // The money journal: DR bank 120 / CR AR control 120.
    let jlines = query_value(
        &fx,
        &format!(
            "SELECT string_agg(a.account_number || ':' || l.debit_amount::text || ':' || l.credit_amount::text, ',' ORDER BY l.ordinal) AS v \
             FROM {} l JOIN {} a ON a.id = l.account_id \
             WHERE l.journal_id = '{journal_id}'",
            fx.tenant.table("book_journal_lines"),
            fx.tenant.table("chart_of_accounts"),
        ),
    )
    .await
    .unwrap();
    assert_eq!(
        jlines, "1000:120.0000:0.0000,1200:0.0000:120.0000",
        "{jlines}"
    );

    // Consumption stamps: bank line MATCHED, session line COMMITTED w/
    // the match binding, match row committed + produced.
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT recon_status AS v FROM {} WHERE bank_line_id = '{line_id}'",
                fx.tenant.table("bank_statement_lines")
            ),
        )
        .await
        .as_deref(),
        Some("MATCHED")
    );
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT resolution || '|' || match_id::text AS v FROM {} \
                 WHERE session_id = '{session_id}' AND bank_line_id = '{line_id}'",
                fx.tenant.table("recon_session_lines")
            ),
        )
        .await
        .unwrap(),
        format!("COMMITTED|{match_id}")
    );
    assert!(match_row_field(&fx, match_id, "committed_command_id")
        .await
        .is_some());

    // The audit spine carries the full lifecycle on both surfaces.
    assert!(
        count_where(
            &fx,
            "recon_match_events",
            &format!("WHERE match_id = '{match_id}' AND kind = 'COMMITTED'")
        )
        .await
            >= 1
    );
    assert!(
        count_where(
            &fx,
            "recon_session_events",
            &format!("WHERE session_id = '{session_id}' AND kind = 'MATCH_COMMITTED'")
        )
        .await
            >= 1
    );

    // Replay under the same idempotency key — the recorded outcome
    // returns byte-for-byte; nothing re-executes.
    let replay = recon::commit_match(
        &fx.harness.registry,
        &fx.owner_ctx,
        "commit-1",
        CommitSpec {
            match_id,
            expected_version: None,
            accounting_date: Some(post_date()),
        },
    )
    .await;
    match &replay {
        Ok(Execution::Replay { receipt, .. }) => {
            assert_eq!(receipt.result.as_ref().unwrap(), &c, "replay bytes differ");
        }
        other => panic!("expected Replay, got {other:?}"),
    }
    assert_eq!(count_where(&fx, "payment_records", "").await, 1);
}

/// A committed match never lets the same statement line book twice —
/// the produced payment is claimed by (bank.statement_line,
/// source_row_key), so a re-drive of the same bank fact dedupes even
/// under a fresh request key; a reversed match's re-commit drives the
/// residual through `unapplied.apply`, never a second payment.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn reimport_same_statement_line_never_double_books() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k03_dedupe").await else {
        panic!("docker required");
    };
    let account = open_account(&fx, "acct-1").await;
    stage_and_drive(&fx, "imp-1", account, &csv_statement()).await;
    let (_invoice, item) = issued_invoice_item(&fx, "d1").await;
    let session_id = session_id_of(&committed(
        &open_session(&fx, "open-1", open_spec(&fx, account)).await,
    ));
    let line_id = line_id_by_ref(&fx, "INV-2001").await;
    let row_key = source_row_key(&fx, line_id).await;

    committed(&generate(&fx, "gen-1", session_id).await);
    let match_id = match_for_line(&fx, line_id).await.unwrap();
    committed(&confirm(&fx, "conf-1", match_id).await);
    let c = committed(&commit_match(&fx, "commit-1", match_id).await);
    let payment_id: Uuid = c["produced"]["payments"][0]["payment_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(open_amount(&fx, item).await, "0.0000");

    // The same bank fact re-driven through the C05 record path under a
    // fresh request key — the provider claim answers, no second payment.
    let dup = sty::RecordSpec {
        source_ref: "rerun:bank-fact".into(),
        amount: money("120.0000"),
        currency: "USD".into(),
        party_id: fx.customer_id,
        book_id: fx.book_id,
        funding_account_id: fx.bank_gl_id,
        accounting_date: post_date(),
        channel: sty::PaymentChannel::BankImport,
        evidence_id: None,
        provider_source: Some(sty::ProviderSource {
            provider: "bank.statement_line".into(),
            source_event_id: row_key.clone(),
        }),
        beneficiary_id: None,
        targets: vec![],
    };
    let r = committed_settlement(
        &settlements::record_receipt(&fx.harness.registry, &fx.owner_ctx, "dup-1", dup).await,
    );
    assert!(r["deduplicated"].as_bool().unwrap(), "{r}");
    assert_eq!(r["payment_id"].as_str().unwrap(), payment_id.to_string());
    assert_eq!(count_where(&fx, "payment_records", "").await, 1);

    // The line is consumed: it is gone from the left slice — a fresh
    // generate emits nothing covering it.
    let g = committed(&generate(&fx, "gen-2", session_id).await);
    for cand in g["candidates"].as_array().unwrap() {
        let cid = cand["candidate_id"].as_str().unwrap();
        let mid = query_value(
            &fx,
            &format!(
                "SELECT match_id::text AS v FROM {} WHERE session_id = '{session_id}' \
                 AND candidate_id = '{cid}'",
                fx.tenant.table("recon_matches")
            ),
        )
        .await
        .unwrap();
        assert_ne!(
            query_value(
                &fx,
                &format!(
                    "SELECT COUNT(*)::text AS v FROM {} WHERE match_id = '{mid}' \
                     AND bank_line_id = '{line_id}'",
                    fx.tenant.table("recon_match_lines")
                ),
            )
            .await
            .unwrap(),
            "1",
            "committed line re-proposed"
        );
    }

    // Undo the commit (reversal): the allocation unwinds, the produced
    // payment stays — the bank fact happened. Then the line is free to
    // reconcile again; regenerating re-emits the identical candidate but
    // its session-unique claim returns the REVERSED row — a fresh
    // proposal for identical content never double-spawns.
    committed(&reverse_match(&fx, "rev-1", match_id).await);
    assert_eq!(
        match_row_field(&fx, match_id, "state").await.as_deref(),
        Some("REVERSED")
    );
    assert_eq!(open_amount(&fx, item).await, "120.0000");
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT recon_status AS v FROM {} WHERE bank_line_id = '{line_id}'",
                fx.tenant.table("bank_statement_lines")
            ),
        )
        .await
        .as_deref(),
        Some("QUEUED")
    );
    let g2 = committed(&generate(&fx, "gen-3", session_id).await);
    // Regeneration legitimately emits NEW pairings — the reversed
    // residual surfaced the produced payment as a linkable right
    // subject — but the REVERSED row stays terminal.
    assert!(
        g2["emitted"].as_str().unwrap().parse::<i64>().unwrap() >= 1,
        "{g2}"
    );
    assert_eq!(
        match_row_field(&fx, match_id, "state").await.as_deref(),
        Some("REVERSED")
    );
    // Committing the reversed row is a typed lifecycle rejection.
    let e = err(&commit_match(&fx, "commit-again", match_id).await);
    assert_eq!(e.code(), "FORBIDDEN");
    assert!(e.reason().contains("match_not_confirmed"), "{e}");

    // The money claim survived the reversal — a re-drive still dedupes.
    let dup2 = sty::RecordSpec {
        source_ref: digest::produced_source_ref(&line_id),
        amount: money("120.0000"),
        currency: "USD".into(),
        party_id: fx.customer_id,
        book_id: fx.book_id,
        funding_account_id: fx.bank_gl_id,
        accounting_date: post_date(),
        channel: sty::PaymentChannel::BankImport,
        evidence_id: None,
        provider_source: Some(sty::ProviderSource {
            provider: "bank.statement_line".into(),
            source_event_id: row_key.clone(),
        }),
        beneficiary_id: None,
        targets: vec![],
    };
    let r2 = committed_settlement(
        &settlements::record_receipt(&fx.harness.registry, &fx.owner_ctx, "dup-2", dup2).await,
    );
    assert!(r2["deduplicated"].as_bool().unwrap(), "{r2}");
    assert_eq!(count_where(&fx, "payment_records", "").await, 1);

    // THE non-duplication proof: a genuinely NEW proposal covering the
    // same bank line + open item commits through the full produce path —
    // and still cannot book a second payment. The (bank.statement_line,
    // source_row_key) claim answers the existing payment; the commit
    // re-drives its unapplied residual onto the item.
    let mid2: Uuid = query_value(
        &fx,
        &format!(
            "SELECT m.match_id::text AS v FROM {} m \
             JOIN {} ml ON ml.match_id = m.match_id \
             WHERE m.session_id = '{session_id}' AND m.state = 'PROPOSED' \
               AND ml.bank_line_id = '{line_id}' \
               AND m.allocations::text LIKE '%{item}%' \
             LIMIT 1",
            fx.tenant.table("recon_matches"),
            fx.tenant.table("recon_match_lines"),
        ),
    )
    .await
    .expect("new proposal covering line+item")
    .parse()
    .unwrap();
    committed(&confirm(&fx, "conf-3", mid2).await);
    let c2 = committed(&commit_match(&fx, "commit-3", mid2).await);
    assert_eq!(
        c2["produced"]["payments"][0]["deduplicated"]
            .as_str()
            .unwrap(),
        "true",
        "{c2}"
    );
    assert_eq!(
        c2["produced"]["payments"][0]["payment_id"]
            .as_str()
            .unwrap(),
        payment_id.to_string()
    );
    assert_eq!(open_amount(&fx, item).await, "0.0000");
    assert_eq!(count_where(&fx, "payment_records", "").await, 1);
    // The line is covered by the terminal REVERSED fact plus the one
    // new COMMITTED row (other fresh proposals covering it stay
    // PROPOSED). The money only ever moved once.
    for (state, expected) in [("REVERSED", 1), ("COMMITTED", 1)] {
        assert_eq!(
            query_value(
                &fx,
                &format!(
                    "SELECT COUNT(*)::text AS v FROM {} ml \
                     JOIN {} m ON m.match_id = ml.match_id \
                     WHERE ml.bank_line_id = '{line_id}' AND m.state = '{state}'",
                    fx.tenant.table("recon_match_lines"),
                    fx.tenant.table("recon_matches"),
                ),
            )
            .await
            .unwrap(),
            expected.to_string()
        );
    }
}

/// A committed match undoes via reversal — new facts, never a delete:
/// the match row persists as REVERSED, the allocations are reversed
/// through the settlements path, the bank lines return to QUEUED and the
/// session membership to PENDING.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn committed_match_undo_is_reversal_not_delete() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k03_rev").await else {
        panic!("docker required");
    };
    let account = open_account(&fx, "acct-1").await;
    stage_and_drive(&fx, "imp-1", account, &csv_statement()).await;
    let (_invoice, item) = issued_invoice_item(&fx, "r1").await;
    let session_id = session_id_of(&committed(
        &open_session(&fx, "open-1", open_spec(&fx, account)).await,
    ));
    let line_id = line_id_by_ref(&fx, "INV-2001").await;
    committed(&generate(&fx, "gen-1", session_id).await);
    let match_id = match_for_line(&fx, line_id).await.unwrap();
    committed(&confirm(&fx, "conf-1", match_id).await);
    let c = committed(&commit_match(&fx, "commit-1", match_id).await);
    let payment_id: Uuid = c["produced"]["payments"][0]["payment_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    let rv = committed(&reverse_match(&fx, "rev-1", match_id).await);
    assert_eq!(rv["state"].as_str().unwrap(), "REVERSED");

    // The match row still exists — reversal is a fact, not a delete.
    assert_eq!(
        count_where(
            &fx,
            "recon_matches",
            &format!("WHERE match_id = '{match_id}'")
        )
        .await,
        1
    );
    assert_eq!(
        match_row_field(&fx, match_id, "state").await.as_deref(),
        Some("REVERSED")
    );
    assert!(match_row_field(&fx, match_id, "reversed_at")
        .await
        .is_some());
    assert!(match_row_field(&fx, match_id, "reversed_command_id")
        .await
        .is_some());

    // The produced payment stays RECORDED — the money fact happened.
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT lifecycle AS v FROM {} WHERE payment_id = '{payment_id}'",
                fx.tenant.table("payment_records")
            ),
        )
        .await
        .as_deref(),
        Some("RECORDED")
    );

    // The item's open amount is restored — the allocation reversed.
    assert_eq!(open_amount(&fx, item).await, "120.0000");
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT COUNT(*)::text AS v FROM {} a WHERE a.kind = 'APPLY' \
                 AND NOT EXISTS (SELECT 1 FROM {} r \
                 WHERE r.reverses_allocation_id = a.allocation_id)",
                fx.tenant.table("ar_allocation_events"),
                fx.tenant.table("ar_allocation_events"),
            ),
        )
        .await
        .unwrap(),
        "0",
        "no live allocation remains"
    );

    // The bank line returns to QUEUED; the session membership returns
    // to PENDING with its match binding cleared (re-reconcilable).
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT recon_status AS v FROM {} WHERE bank_line_id = '{line_id}'",
                fx.tenant.table("bank_statement_lines")
            ),
        )
        .await
        .as_deref(),
        Some("QUEUED")
    );
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT resolution || '|' || COALESCE(match_id::text,'-') AS v FROM {} \
                 WHERE session_id = '{session_id}' AND bank_line_id = '{line_id}'",
                fx.tenant.table("recon_session_lines")
            ),
        )
        .await
        .unwrap(),
        "PENDING|-"
    );

    // Reversal event on the match spine + session spine.
    assert_eq!(
        count_where(
            &fx,
            "recon_match_events",
            &format!("WHERE match_id = '{match_id}' AND kind = 'REVERSED'")
        )
        .await,
        1
    );

    // A rejected match frees before commit: PROPOSED→REJECTED is a free
    // edge — nothing consumed, nothing produced.
    let g = committed(&generate(&fx, "gen-2", session_id).await);
    let _ = g;
    // (the identical proposal reuses its reversed identity — persisted 0)
}

/// Rejecting a proposed match before commit is free — the line stays
/// QUEUED and PENDING; the rejected row persists as the audit fact.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn reject_frees_line_before_commit() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k03_rej").await else {
        panic!("docker required");
    };
    let account = open_account(&fx, "acct-1").await;
    stage_and_drive(&fx, "imp-1", account, &csv_statement()).await;
    let _inv = issued_invoice_item(&fx, "j1").await;
    let session_id = session_id_of(&committed(
        &open_session(&fx, "open-1", open_spec(&fx, account)).await,
    ));
    let line_id = line_id_by_ref(&fx, "INV-2001").await;
    committed(&generate(&fx, "gen-1", session_id).await);
    let match_id = match_for_line(&fx, line_id).await.unwrap();
    committed(&confirm(&fx, "conf-1", match_id).await);
    recon::reject_match(
        &fx.harness.registry,
        &fx.owner_ctx,
        "rej-1",
        RejectSpec {
            match_id,
            reason: Some("wrong pairing".into()),
        },
    )
    .await
    .expect("reject");
    assert_eq!(
        match_row_field(&fx, match_id, "state").await.as_deref(),
        Some("REJECTED")
    );
    assert!(match_row_field(&fx, match_id, "committed_at")
        .await
        .is_none());
    // The line was never consumed.
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT recon_status AS v FROM {} WHERE bank_line_id = '{line_id}'",
                fx.tenant.table("bank_statement_lines")
            ),
        )
        .await
        .as_deref(),
        Some("QUEUED")
    );
    // Committing the rejected match is a typed lifecycle rejection.
    let e = err(&commit_match(&fx, "commit-1", match_id).await);
    assert_eq!(e.code(), "FORBIDDEN");
    assert_eq!(count_where(&fx, "payment_records", "").await, 0);
}

// ===========================================================================
// adjustments + line dispositions
// ===========================================================================

/// The fee line resolves through a real journal: DR expense / CR funding,
/// claimed on (entity, line, classification) so a re-record dedupes;
/// the reason and classification sit on the row — never a silent plug.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn adjustment_posts_journal_with_evidence_and_dedupes() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k03_adj").await else {
        panic!("docker required");
    };
    let account = open_account(&fx, "acct-1").await;
    stage_and_drive(&fx, "imp-1", account, &csv_statement()).await;
    let session_id = session_id_of(&committed(
        &open_session(&fx, "open-1", open_spec(&fx, account)).await,
    ));
    let fee_line = line_id_by_ref(&fx, "FEE-06").await;

    let a = committed(
        &record_adjustment(
            &fx,
            "adj-1",
            session_id,
            fee_line,
            AdjustmentKind::Fee,
            "bank service charge per statement",
        )
        .await,
    );
    let adjustment_id: Uuid = a["adjustment_id"].as_str().unwrap().parse().unwrap();
    let journal_id: Uuid = a["journal_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(a["deduplicated"], serde_json::json!(false));

    // The journal legs: DEBIT line → DR counterpart / CR funding.
    let legs = query_value(
        &fx,
        &format!(
            "SELECT string_agg(a.account_number || ':' || l.debit_amount::text || ':' || l.credit_amount::text, ',' ORDER BY l.ordinal) AS v \
             FROM {} l JOIN {} a ON a.id = l.account_id \
             WHERE l.journal_id = '{journal_id}'",
            fx.tenant.table("book_journal_lines"),
            fx.tenant.table("chart_of_accounts"),
        ),
    )
    .await
    .unwrap();
    assert_eq!(legs, "5000:40.0000:0.0000,1000:0.0000:40.0000", "{legs}");

    // The adjustment row carries the declared classification + reason.
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT classification || '|' || reason AS v FROM {} \
                 WHERE adjustment_id = '{adjustment_id}'",
                fx.tenant.table("recon_adjustments")
            ),
        )
        .await
        .unwrap(),
        "FEE|bank service charge per statement"
    );

    // The line + membership resolve — ADJUSTED counts toward close-out.
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT recon_status AS v FROM {} WHERE bank_line_id = '{fee_line}'",
                fx.tenant.table("bank_statement_lines")
            ),
        )
        .await
        .as_deref(),
        Some("MATCHED")
    );
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT resolution || '|' || adjustment_id::text AS v FROM {} \
                 WHERE session_id = '{session_id}' AND bank_line_id = '{fee_line}'",
                fx.tenant.table("recon_session_lines")
            ),
        )
        .await
        .unwrap(),
        format!("ADJUSTED|{adjustment_id}")
    );

    // Re-record the same classification+line under a NEW request key —
    // the (entity,line,classification) claim dedupes to the same journal.
    let a2 = committed(
        &record_adjustment(
            &fx,
            "adj-1-retry",
            session_id,
            fee_line,
            AdjustmentKind::Fee,
            "bank service charge per statement",
        )
        .await,
    );
    assert_eq!(a2["deduplicated"], serde_json::json!(true));
    assert_eq!(
        a2["adjustment_id"].as_str().unwrap(),
        adjustment_id.to_string()
    );
    assert_eq!(a2["journal_id"].as_str().unwrap(), journal_id.to_string());
    assert_eq!(count_where(&fx, "recon_adjustments", "").await, 1);

    // Same line + same classification + DIFFERENT material → conflict.
    let e = err(&recon::record_adjustment(
        &fx.harness.registry,
        &fx.owner_ctx,
        "adj-conflict",
        AdjustmentSpec {
            session_id,
            bank_line_id: fee_line,
            classification: AdjustmentKind::Fee,
            counterpart_account_id: fx.bank_gl_id, // different account
            reason: "bank service charge per statement".into(),
            evidence_id: None,
            approval_id: None,
            accounting_date: Some(post_date()),
        },
    )
    .await);
    assert_eq!(e.code(), "IDEMPOTENCY_CONFLICT");
    assert_eq!(count_where(&fx, "recon_adjustments", "").await, 1);

    // A reason-less adjustment is refused — the audit never gets a plug.
    let e2 = err(&record_adjustment(
        &fx,
        "adj-noreason",
        session_id,
        fee_line,
        AdjustmentKind::Other,
        "  ",
    )
    .await);
    assert_eq!(e2.code(), "FORBIDDEN");
}

/// Ignore and park are the explicit operator dispositions — ignore needs
/// a reason and lands IGNORED on both surfaces; park lands EXCLUDED +
/// a WorkItem in the `reconciliation` queue (adjudication continues on
/// the workflow surface while close-out stays honest).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn line_ignore_and_park_dispositions() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k03_disp").await else {
        panic!("docker required");
    };
    let account = open_account(&fx, "acct-1").await;
    stage_and_drive(&fx, "imp-1", account, &csv_statement()).await;
    let session_id = session_id_of(&committed(
        &open_session(&fx, "open-1", open_spec(&fx, account)).await,
    ));
    let misc = line_id_by_ref(&fx, "MISC-1").await;
    let audit = line_id_by_ref(&fx, "AUDIT-1").await;

    // Ignore without a reason is refused.
    let e = err(&ignore_line(&fx, "ig-0", session_id, misc, " ").await);
    assert_eq!(e.code(), "FORBIDDEN");

    let ig = committed(&ignore_line(&fx, "ig-1", session_id, misc, "no book side").await);
    assert_eq!(ig["resolution"].as_str().unwrap(), "IGNORED");
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT recon_status AS v FROM {} WHERE bank_line_id = '{misc}'",
                fx.tenant.table("bank_statement_lines")
            ),
        )
        .await
        .as_deref(),
        Some("IGNORED")
    );

    let pk = committed(&park_line(&fx, "pk-1", session_id, audit).await);
    let work_item_id: Uuid = pk["work_item_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(pk["resolution"].as_str().unwrap(), "PARKED");
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT queue || '|' || item_type AS v FROM {} WHERE work_item_id = '{work_item_id}'",
                fx.tenant.table("work_items")
            ),
        )
        .await
        .unwrap(),
        "reconciliation|RECON_LINE_PARKED"
    );
    // Park dedupes on the parked-line key — a second park on the same
    // line is a typed rejection (already resolved).
    let e2 = err(&park_line(&fx, "pk-2", session_id, audit).await);
    assert_eq!(e2.code(), "FORBIDDEN");
    assert!(e2.reason().contains("line_already_resolved"), "{e2}");
}

// ===========================================================================
// close-out
// ===========================================================================

/// The session closes only when every in-window line is resolved and the
/// asserted closing ties: opening + Σ signed lines = closing. A late
/// bank line landing inside a closed window marks the session STALE —
/// a green conclusion never survives a backdated bank fact.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn close_out_ties_balances_and_resolves_all_lines() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k03_close").await else {
        panic!("docker required");
    };
    let account = open_account(&fx, "acct-1").await;
    stage_and_drive(&fx, "imp-1", account, &csv_statement()).await;
    let (_invoice, item) = issued_invoice_item(&fx, "c1").await;
    let session_id = session_id_of(&committed(
        &open_session(&fx, "open-1", open_spec(&fx, account)).await,
    ));
    let pay_line = line_id_by_ref(&fx, "INV-2001").await;
    let fee_line = line_id_by_ref(&fx, "FEE-06").await;
    let misc_line = line_id_by_ref(&fx, "MISC-1").await;
    let audit_line = line_id_by_ref(&fx, "AUDIT-1").await;

    // Pending lines block close — the gate names the count.
    let e = err(&close_session(&fx, "close-0", session_id).await);
    assert_eq!(e.code(), "FORBIDDEN");
    assert!(e.reason().contains("unresolved_lines:4"), "{e}");

    // Resolve: match-commit the payment, adjust the fee, ignore the
    // deposit, park the audit charge.
    committed(&generate(&fx, "gen-1", session_id).await);
    let match_id = match_for_line(&fx, pay_line).await.unwrap();
    committed(&confirm(&fx, "conf-1", match_id).await);
    committed(&commit_match(&fx, "commit-1", match_id).await);
    committed(
        &record_adjustment(
            &fx,
            "adj-1",
            session_id,
            fee_line,
            AdjustmentKind::Fee,
            "bank service charge",
        )
        .await,
    );
    committed(&ignore_line(&fx, "ig-1", session_id, misc_line, "no book side").await);
    committed(&park_line(&fx, "pk-1", session_id, audit_line).await);
    let _ = item;

    let closed = committed(&close_session(&fx, "close-1", session_id).await);
    assert_eq!(closed["status"].as_str().unwrap(), "CLOSED");
    let conclusion = &closed["conclusion"];
    assert_eq!(conclusion["computed_closing"].as_str().unwrap(), CLOSING);
    assert_eq!(conclusion["asserted_closing"].as_str().unwrap(), CLOSING);
    assert_eq!(conclusion["committed"].as_str().unwrap(), "1");
    assert_eq!(conclusion["adjusted"].as_str().unwrap(), "1");
    assert_eq!(conclusion["ignored"].as_str().unwrap(), "1");
    assert_eq!(conclusion["parked"].as_str().unwrap(), "1");

    // A bank line committed into the CLOSED window marks the session
    // STALE and appends the STALE_MARKED audit event.
    stage_and_drive(
        &fx,
        "imp-late",
        account,
        "Date,ValueDate,Amount,Currency,Description,Payee,Reference,TxnId\n\
         2026-06-21,2026-06-21,7.25,USD,Backdated charge,Chase,LATE-1,TXN-901\n",
    )
    .await;
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT status || '|' || (staled_line_id IS NOT NULL)::text AS v FROM {} \
                 WHERE session_id = '{session_id}'",
                fx.tenant.table("recon_sessions")
            ),
        )
        .await
        .unwrap(),
        "STALE|true"
    );
    assert_eq!(
        count_where(
            &fx,
            "recon_session_events",
            &format!("WHERE session_id = '{session_id}' AND kind = 'STALE_MARKED'")
        )
        .await,
        1
    );
}

/// The balance tie is real: a session opened with a closing that does
/// not equal opening + Σ lines refuses close even when everything is
/// resolved.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn close_refuses_when_balance_tie_fails() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k03_tie").await else {
        panic!("docker required");
    };
    let account = open_account(&fx, "acct-1").await;
    // One line in-window: +5.00 — session asserts opening 0 closing 9.99
    // (deliberately wrong — the tie must fail at close).
    stage_and_drive(
        &fx,
        "imp-1",
        account,
        "Date,ValueDate,Amount,Currency,Description,Payee,Reference,TxnId\n\
         2026-06-10,2026-06-10,5.00,USD,Small deposit,Dep,SMALL-1,TXN-9\n",
    )
    .await;
    let mut spec = open_spec(&fx, account);
    spec.opening_balance = Decimal::ZERO;
    spec.closing_balance = money("9.9900");
    let session_id = session_id_of(&committed(&open_session(&fx, "open-1", spec).await));
    let line = line_id_by_ref(&fx, "SMALL-1").await;
    committed(&ignore_line(&fx, "ig-1", session_id, line, "petty cash").await);
    let e = err(&close_session(&fx, "close-1", session_id).await);
    assert_eq!(e.code(), "FORBIDDEN");
    assert!(e.reason().contains("balance_tie_failed"), "{e}");
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT status AS v FROM {} WHERE session_id = '{session_id}'",
                fx.tenant.table("recon_sessions")
            ),
        )
        .await
        .as_deref(),
        Some("OPEN"),
        "failed close must leave the session OPEN"
    );
}

/// Idempotent replay is byte-stable across the command surface: open,
/// generate, commit all return the recorded outcome verbatim under the
/// same idempotency key.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn idempotent_replay_is_byte_stable() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k03_replay").await else {
        panic!("docker required");
    };
    let account = open_account(&fx, "acct-1").await;
    stage_and_drive(&fx, "imp-1", account, &csv_statement()).await;
    let _inv = issued_invoice_item(&fx, "rp").await;

    let spec = open_spec(&fx, account);
    let first = committed(&open_session(&fx, "open-1", spec.clone()).await);
    let replay = open_session(&fx, "open-1", spec).await;
    match &replay {
        Ok(Execution::Replay { receipt, .. }) => {
            assert_eq!(receipt.result.as_ref().unwrap(), &first);
        }
        other => panic!("expected Replay, got {other:?}"),
    }
    let session_id = session_id_of(&first);

    let g1 = committed(&generate(&fx, "gen-1", session_id).await);
    let g2 = generate(&fx, "gen-1", session_id).await;
    match &g2 {
        Ok(Execution::Replay { receipt, .. }) => {
            assert_eq!(receipt.result.as_ref().unwrap(), &g1);
        }
        other => panic!("expected Replay, got {other:?}"),
    }

    let line_id = line_id_by_ref(&fx, "INV-2001").await;
    let match_id = match_for_line(&fx, line_id).await.unwrap();
    committed(&confirm(&fx, "conf-1", match_id).await);
    let c1 = committed(&commit_match(&fx, "commit-1", match_id).await);
    let c2 = commit_match(&fx, "commit-1", match_id).await;
    match &c2 {
        Ok(Execution::Replay { receipt, .. }) => {
            assert_eq!(receipt.result.as_ref().unwrap(), &c1);
        }
        other => panic!("expected Replay, got {other:?}"),
    }
    // Exactly one money event exists.
    assert_eq!(count_where(&fx, "payment_records", "").await, 1);
}
