//! X02 real-Postgres proofs for the treasury lane (handoff §15.3, §25):
//! cash positions keep confirmed / scheduled / expected as DISTINCT
//! states — expected cash never counts as available funds, and the
//! suggestion→intent bridge is the ONLY cash-movement path (a treasury
//! suggestion becomes a normal C05 `payments.prepare` intent with its
//! own bound approval; treasury itself never moves money). The 13-week
//! projection is a deterministic fold over actual open items + approved
//! schedules + registered assumptions, carrying a manifest of cutoff,
//! source watermarks/freshness and assumptions on every persisted run.
//! Statistical/scenario uncertainty lives in a separate, labeled store —
//! never blended into the deterministic projection, never called a
//! guarantee.
//!
//! `#[path]`-include of the module's own `mod.rs` — identical bytes to
//! the post-wiring build (`super::` inside resolves under `treasury`,
//! `crate::` through the shims). The tenant DDL the tests apply is the
//! same byte-identical `treasury::ddl::TENANT_DDL` proposed for the
//! tenant_template migration.

#[path = "common/bank_details.rs"]
mod bank_details;
mod common;
mod finance_harness;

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
    pub mod clock {
        pub use core_lib::finance::clock::*;
    }
    pub mod commands {
        pub use core_lib::finance::commands::*;
    }
    pub mod reporting {
        pub use core_lib::finance::reporting::*;
    }
    pub mod settlements {
        pub use core_lib::finance::settlements::*;
    }
    pub mod fx {
        pub use core_lib::finance::fx::*;
    }
    /// The included treasury tree sees itself through
    /// `crate::finance::treasury::*` — map that to the `#[path]`-included
    /// module below, like the post-wiring crate.
    pub mod treasury {
        #[allow(unused_imports)]
        pub use crate::treasury::*;
    }
}

#[allow(dead_code)]
#[path = "../../src/finance/treasury/mod.rs"]
pub mod treasury;

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, Statement};
use uuid::Uuid;

use core_lib::finance::commands::types::CommandReceipt;
use core_lib::finance::commands::uow::Execution;
use core_lib::finance::commercial::master_data::service as md;
use core_lib::finance::commercial::master_data::types as mdty;
use core_lib::finance::settlements::service as c05;
use core_lib::finance::settlements::types as st;
use core_lib::finance::{authorization, context, identity};
use core_lib::workspaces::OWNER_SCOPES;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};

use treasury::error::TreasuryError;
use treasury::service;
use treasury::types::*;

fn skip() -> bool {
    common::docker_tests_disabled()
}

const BANK_ACCOUNT: &str = "1000";
const RESERVE_ACCOUNT: &str = "1010";
const AR_CONTROL: &str = "1200";
const AP_CONTROL: &str = "2100";
const REVENUE: &str = "4000";
const AS_OF: &str = "2026-06-15";

// ---------------------------------------------------------------------------
// fixture
// ---------------------------------------------------------------------------

struct Fx {
    harness: FinanceHarness,
    tenant: TenantFixture,
    book_id: Uuid,
    entity_id: Uuid,
    owner: Uuid,
    owner_ctx: authorization::ResolvedExecutionContext,
    approver_ctx: authorization::ResolvedExecutionContext,
    auditor_ctx: authorization::ResolvedExecutionContext,
    denied_ctx: authorization::ResolvedExecutionContext,
    /// `chart_of_accounts` id for `1000` — the declared operating account.
    cash_account_id: Uuid,
    /// `chart_of_accounts` id for `1010` — a second declared account (EUR).
    reserve_account_id: Uuid,
    /// `bank_accounts.bank_account_id` — bound to `1000`.
    bank_conn_id: Uuid,
    ar_account_id: Uuid,
    ap_account_id: Uuid,
    customer_id: Uuid,
    vendor_id: Uuid,
    june_period_id: Uuid,
    journal_id: Uuid,
}

async fn fixture() -> Option<Fx> {
    if skip() {
        return None;
    }
    let harness = FinanceHarness::boot("finance_treasury").await?;
    let tenant = harness.pool_tenant("treasury").await;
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
    let approver = Uuid::new_v4();
    let auditor = Uuid::new_v4();
    let denied = Uuid::new_v4();
    for user in [owner, approver, auditor, denied] {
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
    catalog_assign(
        &harness,
        approver,
        tenant.tenant_id,
        "COMPANY_OWNER",
        &scopes_sql(&[OWNER_SCOPES, &["invoice:approve"]].concat()),
    )
    .await;
    catalog_assign(
        &harness,
        auditor,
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
        core_lib::finance::receivables::ddl::TENANT_DDL,
        core_lib::finance::payables::ddl::TENANT_DDL,
        core_lib::finance::settlements::ddl::TENANT_DDL,
        core_lib::finance::banking::TENANT_DDL,
        core_lib::finance::fx::ddl::TENANT_DDL,
        treasury::ddl::TENANT_DDL,
    ] {
        ht.exec(ddl).await.expect("tenant ddl");
    }
    ht.exec(&bank_details::setup(
        mapped.entity_id,
        &[("treasury", "3000")],
    ))
    .await
    .expect("sealed accounts");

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
        (8, "2026-08", "2026-08-01", "2026-09-01"),
        (9, "2026-09", "2026-09-01", "2026-10-01"),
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
         ('1010','Reserve bank','ASSET',0,true), \
         ('1200','Accounts receivable','ASSET',0,true), \
         ('2100','Accounts payable','LIABILITY',0,true), \
         ('4000','Revenue','REVENUE',0,true), \
         ('5000','Expense','EXPENSE',0,true)",
    )
    .await
    .expect("chart seed");

    let cmd = Uuid::new_v4();
    let customer_id = Uuid::new_v4();
    let vendor_id = Uuid::new_v4();
    for (pid, name, role) in [
        (customer_id, "Customer Corp", "CUSTOMER"),
        (vendor_id, "Vendor Corp", "VENDOR"),
    ] {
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

    async fn lookup(ht: &finance_harness::fixtures::HarnessTx, number: &str) -> Uuid {
        ht.tx
            .query_one(Statement::from_string(
                sea_orm::DbBackend::Postgres,
                format!(
                    "SELECT id::text AS v FROM chart_of_accounts WHERE account_number = '{number}'"
                ),
            ))
            .await
            .expect("account lookup")
            .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
            .and_then(|s| Uuid::parse_str(&s).ok())
            .expect("account row")
    }
    let cash_account_id = lookup(&ht, BANK_ACCOUNT).await;
    let reserve_account_id = lookup(&ht, RESERVE_ACCOUNT).await;
    let ar_account_id = lookup(&ht, AR_CONTROL).await;
    let ap_account_id = lookup(&ht, AP_CONTROL).await;

    // Confirmed cash: a posted journal debiting 1000 USD 50,000 (and the
    // balancing credit). Bank-reported cash comes from committed
    // bank_statement_lines seeded per test.
    let journal_id = Uuid::new_v4();
    ht.exec(&format!(
        "INSERT INTO book_journals \
         (id, book_id, entity_id, fiscal_period_id, head_seq, accounting_date, \
          description, source_event_id, command_id) \
         VALUES ('{journal_id}', '{}', '{}', '{june_period_id}', 1, '{AS_OF}', \
          'opening balance', '{}', '{cmd}')",
        book.id,
        mapped.entity_id,
        Uuid::new_v4()
    ))
    .await
    .expect("journal seed");
    for (ordinal, acct, number, debit, credit) in [
        (1, cash_account_id, BANK_ACCOUNT, "50000.0000", "0.0000"),
        (
            2,
            {
                ht.tx
                    .query_one(Statement::from_string(
                        sea_orm::DbBackend::Postgres,
                        "SELECT id::text AS v FROM chart_of_accounts WHERE account_number = '4000'"
                            .to_string(),
                    ))
                    .await
                    .expect("acct")
                    .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
                    .and_then(|s| Uuid::parse_str(&s).ok())
                    .expect("revenue acct")
            },
            REVENUE,
            "0.0000",
            "50000.0000",
        ),
    ] {
        ht.exec(&format!(
            "INSERT INTO book_journal_lines \
             (id, journal_id, book_id, ordinal, account_id, account_number, \
              accounting_date, debit_amount, credit_amount, currency, \
              functional_debit, functional_credit, functional_currency, \
              source_event_id) \
             VALUES ('{}', '{journal_id}', '{}', {ordinal}, '{acct}', '{number}', \
             '{AS_OF}', '{debit}', '{credit}', 'USD', '{debit}', '{credit}', 'USD', '{}')",
            Uuid::new_v4(),
            book.id,
            Uuid::new_v4()
        ))
        .await
        .expect("journal line seed");
    }

    // Bank connector row bound to ledger account 1000.
    let bank_conn_id = Uuid::new_v4();
    ht.exec(&format!(
        "INSERT INTO bank_accounts \
         (bank_account_id, entity_id, account_key, display_name, institution, \
          currency, external_ref_masked, connector, posting_role, \
          ledger_account_id, clearing_account_id, status, \
          opened_command_id, opened_by_kind, opened_by_id) \
         VALUES ('{bank_conn_id}', '{}', 'main', 'Operating checking', 'Test Bank', \
          'USD', '****1111', 'MANUAL', 'LEDGER', '{cash_account_id}', NULL, 'ACTIVE', \
          '{cmd}', 'USER', '{owner}')",
        mapped.entity_id
    ))
    .await
    .expect("bank account seed");

    ht.commit().await.expect("fixture commit");

    let owner_ctx = resolve(&harness, &tenant, &owner, mapped.entity_id, book.id).await;
    let approver_ctx = resolve(&harness, &tenant, &approver, mapped.entity_id, book.id).await;
    let auditor_ctx = resolve(&harness, &tenant, &auditor, mapped.entity_id, book.id).await;
    let denied_ctx = resolve(&harness, &tenant, &denied, mapped.entity_id, book.id).await;

    Some(Fx {
        harness,
        tenant,
        book_id: book.id,
        entity_id: mapped.entity_id,
        owner,
        owner_ctx,
        approver_ctx,
        auditor_ctx,
        denied_ctx,
        cash_account_id,
        reserve_account_id,
        bank_conn_id,
        ar_account_id,
        ap_account_id,
        customer_id,
        vendor_id,
        june_period_id,
        journal_id,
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
            correlation_id: Some("corr-x02".into()),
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
             VALUES ('{user}','{user}@x02.test','!external-auth','','') \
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

// ---- helpers ---------------------------------------------------------------

/// What a command came to, without the record it is about: the logs of these
/// tests are public.
fn outcome(receipt: &CommandReceipt) -> (&str, Option<&str>) {
    (receipt.state.as_str(), receipt.error_code.as_deref())
}

fn committed(exec: &Result<Execution, TreasuryError>) -> serde_json::Value {
    let exec = exec.as_ref().expect("execution");
    let receipt = match exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    assert_eq!(outcome(receipt), ("SUCCEEDED", None));
    receipt.result.clone().expect("result json")
}

fn denied(exec: &Result<Execution, TreasuryError>, code: &str) -> String {
    match exec {
        Ok(Execution::Committed { receipt, .. }) | Ok(Execution::Replay { receipt, .. }) => {
            assert_eq!(outcome(receipt), ("DENIED", Some(code)));
            receipt.error_reason.clone().unwrap_or_default()
        }
        Err(e) => {
            assert_eq!(e.code(), code, "{e:?}");
            e.reason().to_string()
        }
    }
}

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

async fn declare_usd_cash(fx: &Fx) -> serde_json::Value {
    committed(
        &service::declare_cash_account(
            &fx.harness.registry,
            &fx.owner_ctx,
            &format!("decl-{}", Uuid::new_v4()),
            CashAccountSpec {
                cash_key: "operating".into(),
                account_id: fx.cash_account_id,
                bank_account_id: Some(fx.bank_conn_id),
                role: "OPERATING_CASH".into(),
                currency: context::CurrencyCode::parse("USD").unwrap(),
                restricted_amount: Decimal::ZERO,
                restricted_reason: None,
                status: "ACTIVE".into(),
            },
        )
        .await,
    )
}

async fn seed_ar_item(fx: &Fx, amount: &str, due: &str, currency: &str) -> Uuid {
    let header_id = Uuid::new_v4();
    let tref = format!("tref-{}", &header_id.simple().to_string()[..8]);
    let item_id = Uuid::new_v4();
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    ht.exec(&format!(
        "INSERT INTO commercial_headers_v2 \
         (header_id, entity_id, document_kind, status, party_id, book_id, \
          temporary_ref, currency, created_command_id, created_by_kind, created_by_id) \
         VALUES ('{header_id}', '{}', 'INVOICE', 'ISSUED', '{}', '{}', \
          '{tref}', '{currency}', '{}', 'USER', '{}')",
        fx.entity_id,
        fx.customer_id,
        fx.book_id,
        Uuid::new_v4(),
        fx.owner
    ))
    .await
    .expect("ar header seed");
    ht.exec(&format!(
        "INSERT INTO ar_open_items \
         (open_item_id, entity_id, origin_header_id, party_id, book_id, \
          document_number, currency, original_amount, posted_date, due_date, \
          control_account_id, control_account_number, issue_journal_id, \
          snapshot_digest, lifecycle, open_amount, event_seq, \
          created_command_id) \
         VALUES ('{item_id}', '{}', '{header_id}', '{}', '{}', 'INV-{item_id}', \
          '{currency}', '{amount}', '2026-06-01', '{due}', '{}', '{AR_CONTROL}', \
          '{}', 'snap-{item_id}', 'OPEN', '{amount}', 0, '{}')",
        fx.entity_id,
        fx.customer_id,
        fx.book_id,
        fx.ar_account_id,
        fx.journal_id,
        Uuid::new_v4()
    ))
    .await
    .expect("ar item seed");
    ht.commit().await.expect("seed commit");
    item_id
}

async fn seed_ap_item(fx: &Fx, amount: &str, due: &str, currency: &str) -> Uuid {
    let header_id = Uuid::new_v4();
    let tref = format!("tref-{}", &header_id.simple().to_string()[..8]);
    let item_id = Uuid::new_v4();
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    ht.exec(&format!(
        "INSERT INTO commercial_headers_v2 \
         (header_id, entity_id, document_kind, status, party_id, book_id, \
          temporary_ref, currency, created_command_id, created_by_kind, created_by_id) \
         VALUES ('{header_id}', '{}', 'BILL', 'ISSUED', '{}', '{}', \
          '{tref}', '{currency}', '{}', 'USER', '{}')",
        fx.entity_id,
        fx.vendor_id,
        fx.book_id,
        Uuid::new_v4(),
        fx.owner
    ))
    .await
    .expect("ap header seed");
    ht.exec(&format!(
        "INSERT INTO ap_open_items \
         (open_item_id, entity_id, origin_header_id, party_id, book_id, \
          document_number, currency, original_amount, posted_date, due_date, \
          control_account_id, control_account_number, issue_journal_id, \
          snapshot_digest, lifecycle, open_amount, event_seq, \
          created_command_id) \
         VALUES ('{item_id}', '{}', '{header_id}', '{}', '{}', 'BILL-{item_id}', \
          '{currency}', '{amount}', '2026-06-01', '{due}', '{}', '{AP_CONTROL}', \
          '{}', 'snap-{item_id}', 'OPEN', '{amount}', 0, '{}')",
        fx.entity_id,
        fx.vendor_id,
        fx.book_id,
        fx.ap_account_id,
        fx.journal_id,
        Uuid::new_v4()
    ))
    .await
    .expect("ap item seed");
    ht.commit().await.expect("seed commit");
    item_id
}

/// An APPROVED payment intent (a scheduled outflow) at `value_date`.
async fn seed_approved_intent(
    fx: &Fx,
    beneficiary_id: Uuid,
    amount: &str,
    value_date: &str,
    funding_account_id: Uuid,
) -> Uuid {
    let intent_id = Uuid::new_v4();
    let digest64 = format!("{i}{i}", i = intent_id.simple());
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    ht.exec(&format!(
        "INSERT INTO payment_intents \
         (intent_id, entity_id, party_id, book_id, currency, beneficiary_id, \
          beneficiary_revision, funding_account_id, value_date, connector, \
          targets, total, intent_digest, approval_id, lifecycle, event_seq, \
          created_command_id) \
         VALUES ('{intent_id}', '{}', '{}', '{}', 'USD', '{beneficiary_id}', 1, \
          '{funding_account_id}', '{value_date}', 'SANDBOX', '[]'::jsonb, \
          '{amount}', '{digest64}', '{}', 'APPROVED', 2, '{}')",
        fx.entity_id,
        fx.vendor_id,
        fx.book_id,
        Uuid::new_v4(),
        Uuid::new_v4()
    ))
    .await
    .expect("intent seed");
    for (seq, kind) in [(1, "PREPARED"), (2, "APPROVED")] {
        ht.exec(&format!(
            "INSERT INTO payment_intent_events \
             (event_id, entity_id, intent_id, seq, kind, detail, command_id) \
             VALUES ('{}', '{}', '{intent_id}', {seq}, '{kind}', '{{}}'::jsonb, '{}')",
            Uuid::new_v4(),
            fx.entity_id,
            Uuid::new_v4()
        ))
        .await
        .expect("intent event seed");
    }
    ht.commit().await.expect("seed commit");
    intent_id
}

/// Committed bank statement lines (the bank-reported balance source).

// ---------------------------------------------------------------------------
// 1. expected cash never counts as available funds
// ---------------------------------------------------------------------------

#[tokio::test]
async fn x02_expected_cash_never_counts_as_available() {
    let Some(fx) = fixture().await else {
        return;
    };
    declare_usd_cash(&fx).await;
    // Declared restriction — the only thing that reduces available funds
    // besides the balance itself.
    committed(
        &service::declare_cash_account(
            &fx.harness.registry,
            &fx.owner_ctx,
            "decl-restricted",
            CashAccountSpec {
                cash_key: "operating".into(),
                account_id: fx.cash_account_id,
                bank_account_id: Some(fx.bank_conn_id),
                role: "OPERATING_CASH".into(),
                currency: context::CurrencyCode::parse("USD").unwrap(),
                restricted_amount: Decimal::new(1000, 0),
                restricted_reason: Some("holdback".into()),
                status: "ACTIVE".into(),
            },
        )
        .await,
    );
    seed_ar_item(&fx, "7000.0000", "2026-06-25", "USD").await;

    let pos = service::cash_positions(
        &fx.harness.registry,
        &fx.owner_ctx,
        fx.entity_id,
        fx.book_id,
    )
    .await
    .expect("positions");

    let acct = &pos["accounts"][0];
    assert_eq!(
        acct["account_id"].as_str().unwrap(),
        fx.cash_account_id.to_string()
    );
    // Confirmed book balance 50,000 — restricted 1,000 → available 49,000.
    // The 7,000 AR expectation exists ONLY under `expected`, never inside
    // `available`.
    assert_eq!(acct["book_balance"].as_str().unwrap(), "50000.0000");
    assert_eq!(acct["restricted"].as_str().unwrap(), "1000.0000");
    assert_eq!(acct["available"].as_str().unwrap(), "49000.0000");
    assert_eq!(
        pos["totals"]["confirmed"]["available"].as_str().unwrap(),
        "49000.0000"
    );
    assert_eq!(
        pos["totals"]["expected"]["inflows"].as_str().unwrap(),
        "7000.0000"
    );
    // The read names the states separately — no blendable total exists.
    assert!(pos["totals"]["confirmed"]
        .get("expected_including")
        .is_none());
    assert_eq!(
        pos["disclosures"].as_array().unwrap(),
        &serde_json::json!(["expected_cash_is_not_available_funds"])
            .as_array()
            .unwrap()[..]
    );
}

#[tokio::test]
async fn x02_available_never_leaks_scheduled_or_expected() {
    let Some(fx) = fixture().await else {
        return;
    };
    declare_usd_cash(&fx).await;
    let ben = register_beneficiary(&fx).await;
    seed_approved_intent(&fx, ben, "5000.0000", "2026-06-22", fx.cash_account_id).await;
    seed_ar_item(&fx, "9000.0000", "2026-06-20", "USD").await;

    let pos = service::cash_positions(
        &fx.harness.registry,
        &fx.owner_ctx,
        fx.entity_id,
        fx.book_id,
    )
    .await
    .expect("positions");
    // Available funds: only confirmed balance minus declared restrictions.
    // Scheduled commitment 5,000 sits in `scheduled`; expected 9,000 in
    // `expected` — neither touches `available`.
    assert_eq!(
        pos["totals"]["confirmed"]["available"].as_str().unwrap(),
        "50000.0000"
    );
    assert_eq!(
        pos["totals"]["scheduled"]["outflows"].as_str().unwrap(),
        "5000.0000"
    );
    assert_eq!(
        pos["totals"]["expected"]["inflows"].as_str().unwrap(),
        "9000.0000"
    );
}

// ---------------------------------------------------------------------------
// 2. forecast manifest — cutoff, sources, assumptions, confidence
// ---------------------------------------------------------------------------

#[tokio::test]
async fn x02_forecast_manifest_carries_cutoff_and_assumptions() {
    let Some(fx) = fixture().await else {
        return;
    };
    declare_usd_cash(&fx).await;
    seed_ar_item(&fx, "7000.0000", "2026-06-25", "USD").await;
    let assumption = committed(
        &service::register_assumption(
            &fx.harness.registry,
            &fx.owner_ctx,
            "asm-tax",
            AssumptionSpec {
                kind: "TAX_OBLIGATION".into(),
                amount: Decimal::new(2500, 0),
                currency: context::CurrencyCode::parse("USD").unwrap(),
                expected_date: context::AccountingDate::parse("2026-07-10").unwrap(),
                source_label: "q2-sales-tax".into(),
                source_as_of: context::AccountingDate::parse("2026-06-14").unwrap(),
                party_id: None,
                note: Some("quarterly estimate".into()),
            },
        )
        .await,
    );
    let assumption_id = assumption["assumption_id"].as_str().unwrap().to_string();

    let run = committed(
        &service::run_forecast(
            &fx.harness.registry,
            &fx.owner_ctx,
            "fc-1",
            ForecastSpec {
                as_of: context::AccountingDate::parse(AS_OF).unwrap(),
                source_max_age_secs: 86_400,
                notes: None,
            },
        )
        .await,
    );

    // Manifest — the cutoff + snapshot the forecast was computed under.
    let manifest = &run["manifest"];
    assert_eq!(
        manifest["cutoff"]["accounting_cutoff"].as_str().unwrap(),
        AS_OF
    );
    assert!(manifest["cutoff"]["snapshot"]
        .as_str()
        .unwrap()
        .contains(':'));
    assert!(manifest["cutoff"]["read_at"].as_str().is_some());
    // Every contributing source carries a watermark + freshness verdict.
    let kinds: Vec<&str> = manifest["sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["kind"].as_str().unwrap())
        .collect();
    for k in [
        "ledger_balances",
        "bank_statements",
        "ar_open_items",
        "ap_open_items",
        "payment_intents",
        "treasury_assumptions",
        "ic_operations",
    ] {
        assert!(kinds.contains(&k), "missing source kind {k} in {kinds:?}");
    }
    assert!(!manifest["stale_sources"].as_bool().unwrap());
    // Registered assumptions are named on the manifest — never implicit.
    let assumption_ids: Vec<String> = manifest["assumptions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["assumption_id"].as_str().unwrap().to_string())
        .collect();
    assert!(assumption_ids.contains(&assumption_id));
    // Confidence basis names what the projection is — deterministic fold.
    assert_eq!(
        manifest["confidence"]["basis"].as_str().unwrap(),
        "DETERMINISTIC_INPUTS"
    );
    assert_eq!(run["kind"].as_str().unwrap(), "DETERMINISTIC_13W");
    assert_eq!(run["horizon_weeks"].as_i64().unwrap(), 13);
}

#[tokio::test]
async fn x02_stale_source_forecast_disclosed() {
    let Some(fx) = fixture().await else {
        return;
    };
    declare_usd_cash(&fx).await;
    // A source whose watermark is far behind the requested cutoff —
    // `source_as_of` is the declared source-data date the freshness check
    // reads (append-only rows are never backdated).
    committed(
        &service::register_assumption(
            &fx.harness.registry,
            &fx.owner_ctx,
            "asm-stale",
            AssumptionSpec {
                kind: "EXPECTED_INFLOW".into(),
                amount: Decimal::new(1000, 0),
                currency: context::CurrencyCode::parse("USD").unwrap(),
                expected_date: context::AccountingDate::parse("2026-06-20").unwrap(),
                source_label: "ops-plan".into(),
                // A January source-data date is stale by the June cutoff.
                source_as_of: context::AccountingDate::parse("2026-01-01").unwrap(),
                party_id: None,
                note: None,
            },
        )
        .await,
    );

    let run = committed(
        &service::run_forecast(
            &fx.harness.registry,
            &fx.owner_ctx,
            "fc-stale",
            ForecastSpec {
                as_of: context::AccountingDate::parse(AS_OF).unwrap(),
                // 7-day freshness: a January watermark is stale by June.
                source_max_age_secs: 7 * 86_400,
                notes: None,
            },
        )
        .await,
    );
    let manifest = &run["manifest"];
    assert!(manifest["stale_sources"].as_bool().unwrap());
    let stale: Vec<&str> = manifest["sources"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["stale"].as_bool().unwrap())
        .map(|s| s["kind"].as_str().unwrap())
        .collect();
    assert_eq!(stale, vec!["treasury_assumptions"]);
}

// ---------------------------------------------------------------------------
// 3. deterministic 13-week projection reproduces exactly
// ---------------------------------------------------------------------------

#[tokio::test]
async fn x02_deterministic_projection_reproduces_from_manifest() {
    let Some(fx) = fixture().await else {
        return;
    };
    declare_usd_cash(&fx).await;
    let ben = register_beneficiary(&fx).await;
    seed_approved_intent(&fx, ben, "5000.0000", "2026-06-22", fx.cash_account_id).await;
    seed_ar_item(&fx, "7000.0000", "2026-06-25", "USD").await;
    seed_ap_item(&fx, "3000.0000", "2026-07-08", "USD").await;

    let run = committed(
        &service::run_forecast(
            &fx.harness.registry,
            &fx.owner_ctx,
            "fc-det",
            ForecastSpec {
                as_of: context::AccountingDate::parse(AS_OF).unwrap(),
                source_max_age_secs: 86_400,
                notes: None,
            },
        )
        .await,
    );
    let run_id = run["forecast_run_id"].as_str().unwrap();

    // Week 0 opens at the confirmed floor (balance − restricted).
    let weeks = run["weeks"].as_array().unwrap();
    assert_eq!(weeks.len(), 13);
    assert_eq!(weeks[0]["floor_close"].as_str().unwrap(), "50000.0000");
    // Week 1 (Jun 22–28): scheduled out 5,000 + expected in 7,000.
    assert_eq!(weeks[1]["scheduled_out"].as_str().unwrap(), "5000.0000");
    assert_eq!(weeks[1]["expected_in"].as_str().unwrap(), "7000.0000");
    assert_eq!(weeks[1]["floor_close"].as_str().unwrap(), "45000.0000");
    assert_eq!(weeks[1]["projected_close"].as_str().unwrap(), "52000.0000");
    // Week 3 (Jul 6–12): expected out 3,000.
    assert_eq!(weeks[3]["expected_out"].as_str().unwrap(), "3000.0000");
    assert_eq!(weeks[3]["floor_close"].as_str().unwrap(), "45000.0000");
    assert_eq!(weeks[3]["projected_close"].as_str().unwrap(), "49000.0000");

    // Replay from the persisted manifest reproduces the identical
    // projection digest — pure function over recorded inputs.
    let manifest = treasury::projection::manifest_of(&run["manifest"]);
    let replayed = treasury::projection::replay_projection(&manifest).expect("replay");
    assert_eq!(replayed, run["projection_digest"].as_str().unwrap());

    // A second run over unchanged state produces the same digests —
    // determinism is reproducible, not accidental.
    let run2 = committed(
        &service::run_forecast(
            &fx.harness.registry,
            &fx.owner_ctx,
            "fc-det-2",
            ForecastSpec {
                as_of: context::AccountingDate::parse(AS_OF).unwrap(),
                source_max_age_secs: 86_400,
                notes: None,
            },
        )
        .await,
    );
    assert_eq!(run2["projection_digest"], run["projection_digest"]);
    assert_eq!(run2["inputs_digest"], run["inputs_digest"]);

    let detail = service::get_forecast(
        &fx.harness.registry,
        &fx.owner_ctx,
        Uuid::parse_str(run_id).unwrap(),
    )
    .await
    .expect("get_forecast");
    assert_eq!(
        detail["lines"].as_array().unwrap().len(),
        // 1 OPEN_CONFIRMED + 13 weeks × (2 scheduled + 2 expected + 2 closes)
        1 + 13 * 6
    );
}

#[tokio::test]
async fn x02_forecast_fold_exact_per_source() {
    let Some(fx) = fixture().await else {
        return;
    };
    declare_usd_cash(&fx).await;
    // Overdue items fold into week 0 flagged overdue — never silently dropped.
    seed_ar_item(&fx, "100.0000", "2026-06-10", "USD").await;
    seed_ar_item(&fx, "200.0000", "2026-06-15", "USD").await;
    seed_ar_item(&fx, "400.0000", "2026-06-16", "USD").await;

    let run = committed(
        &service::run_forecast(
            &fx.harness.registry,
            &fx.owner_ctx,
            "fc-fold",
            ForecastSpec {
                as_of: context::AccountingDate::parse(AS_OF).unwrap(),
                source_max_age_secs: 86_400,
                notes: None,
            },
        )
        .await,
    );
    let weeks = run["weeks"].as_array().unwrap();
    assert_eq!(weeks[0]["expected_in"].as_str().unwrap(), "300.0000");
    assert_eq!(weeks[0]["overdue_in"].as_str().unwrap(), "100.0000");
    assert_eq!(weeks[1]["expected_in"].as_str().unwrap(), "400.0000");
    assert_eq!(weeks[12]["expected_in"].as_str().unwrap(), "0.0000");
}

// ---------------------------------------------------------------------------
// 4. suggestion → real C05 intent, approval-bound
// ---------------------------------------------------------------------------

async fn register_beneficiary(fx: &Fx) -> Uuid {
    let exec = md::register_beneficiary(
        &fx.harness.registry,
        &fx.owner_ctx,
        &format!("ben-{}", Uuid::new_v4()),
        mdty::BeneficiarySpec {
            party_id: fx.vendor_id,
            label: "main".into(),
            currency: "USD".into(),
            account_display: "****3000".into(),
            secret_ref: bank_details::reference("treasury"),
            evidence_id: None,
        },
    )
    .await
    .expect("beneficiary");
    let receipt = match exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    assert_eq!(outcome(&receipt), ("SUCCEEDED", None));
    let rb = receipt.result.clone().unwrap();
    rb["beneficiary_id"].as_str().unwrap().parse().unwrap()
}

#[tokio::test]
async fn x02_suggestion_apply_creates_c05_intent_requiring_approval() {
    let Some(fx) = fixture().await else {
        return;
    };
    declare_usd_cash(&fx).await;
    let beneficiary_id = register_beneficiary(&fx).await;
    let item = seed_ap_item(&fx, "4000.0000", "2026-06-20", "USD").await;

    // Propose a treasury cash-movement suggestion.
    let sug = committed(
        &service::propose_suggestion(
            &fx.harness.registry,
            &fx.owner_ctx,
            "sug-1",
            SuggestionSpec {
                kind: "SCHEDULE_PAYMENT".into(),
                forecast_run_id: None,
                party_id: fx.vendor_id,
                beneficiary_id,
                funding_account_id: fx.cash_account_id,
                value_date: context::AccountingDate::parse("2026-06-18").unwrap(),
                targets: vec![st::PaymentTarget {
                    open_item_id: item,
                    amount: Decimal::new(4000, 0),
                }],
                note: Some("early settlement".into()),
            },
        )
        .await,
    );
    let suggestion_id = sug["suggestion_id"].as_str().unwrap();
    assert_eq!(sug["status"].as_str().unwrap(), "PROPOSED");

    // Apply — a NORMAL C05 intent is created (PREPARED) with its bound
    // approval; the suggestion links it. Treasury never moves money.
    let applied = committed(
        &service::apply_suggestion(
            &fx.harness.registry,
            &fx.owner_ctx,
            "sug-apply-1",
            ApplySpec {
                suggestion_id: Uuid::parse_str(suggestion_id).unwrap(),
                connector: st::IntentConnector::Sandbox,
                ttl_secs: None,
            },
        )
        .await,
    );
    assert_eq!(applied["status"].as_str().unwrap(), "INTENT_CREATED");
    let intent_id = applied["intent_id"].as_str().unwrap();
    let approval_id = applied["approval_id"].as_str().unwrap();

    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT lifecycle::text AS v FROM {} WHERE intent_id = '{intent_id}'",
                fx.tenant.table("payment_intents")
            ),
        )
        .await
        .as_deref(),
        Some("PREPARED")
    );
    // The intent came through the C05 prepare path — the approval is bound
    // to the intent digest and pending a payment:approve decision.
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT state::text AS v FROM {} WHERE approval_id = '{approval_id}'",
                fx.tenant.table("approvals")
            ),
        )
        .await
        .as_deref(),
        Some("REQUESTED")
    );

    // The approval gates release — approve through C05, the intent moves.
    let ra = c05::approve(
        &fx.harness.registry,
        &fx.approver_ctx,
        "appr-x02",
        st::ApproveSpec {
            intent_id: Uuid::parse_str(intent_id).unwrap(),
            decision: "APPROVE".into(),
            reason: Some("scheduled".into()),
        },
    )
    .await
    .expect("approve");
    let receipt = match &ra {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
    assert_eq!(
        receipt.result.as_ref().unwrap()["lifecycle"]
            .as_str()
            .unwrap(),
        "APPROVED"
    );

    // Double-apply is rejected — one suggestion funds one intent.
    let err = service::apply_suggestion(
        &fx.harness.registry,
        &fx.owner_ctx,
        "sug-apply-2",
        ApplySpec {
            suggestion_id: Uuid::parse_str(suggestion_id).unwrap(),
            connector: st::IntentConnector::Sandbox,
            ttl_secs: None,
        },
    )
    .await;
    denied(&err, "FORBIDDEN");
}

#[tokio::test]
async fn x02_apply_denies_when_confirmed_cover_short() {
    let Some(fx) = fixture().await else {
        return;
    };
    declare_usd_cash(&fx).await;
    let beneficiary_id = register_beneficiary(&fx).await;
    // Confirmed balance is 50,000 — a 60,000 suggestion must not create an
    // intent, even though expected receipts (below) could "cover" it.
    let item = seed_ap_item(&fx, "60000.0000", "2026-06-20", "USD").await;
    seed_ar_item(&fx, "100000.0000", "2026-06-19", "USD").await;

    let sug = committed(
        &service::propose_suggestion(
            &fx.harness.registry,
            &fx.owner_ctx,
            "sug-big",
            SuggestionSpec {
                kind: "SCHEDULE_PAYMENT".into(),
                forecast_run_id: None,
                party_id: fx.vendor_id,
                beneficiary_id,
                funding_account_id: fx.cash_account_id,
                value_date: context::AccountingDate::parse("2026-06-20").unwrap(),
                targets: vec![st::PaymentTarget {
                    open_item_id: item,
                    amount: Decimal::new(60000, 0),
                }],
                note: None,
            },
        )
        .await,
    );
    let suggestion_id = Uuid::parse_str(sug["suggestion_id"].as_str().unwrap()).unwrap();

    let err = service::apply_suggestion(
        &fx.harness.registry,
        &fx.owner_ctx,
        "sug-apply-big",
        ApplySpec {
            suggestion_id,
            connector: st::IntentConnector::Sandbox,
            ttl_secs: None,
        },
    )
    .await;
    let reason = denied(&err, "FORBIDDEN");
    assert!(reason.contains("insufficient_confirmed_funds"), "{reason}");
    // No intent row exists — treasury never bypasses the cover check.
    assert_eq!(count_where(&fx, "payment_intents", "WHERE 1=1").await, 0);
    // The suggestion stays PROPOSED — a denied apply is not consumption.
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT status::text AS v FROM {} WHERE suggestion_id = '{suggestion_id}'",
                fx.tenant.table("treasury_suggestions")
            ),
        )
        .await
        .as_deref(),
        Some("PROPOSED")
    );
}

#[tokio::test]
async fn x02_cover_includes_prior_scheduled_commitments() {
    let Some(fx) = fixture().await else {
        return;
    };
    declare_usd_cash(&fx).await;
    let beneficiary_id = register_beneficiary(&fx).await;
    // Confirmed 50,000; a 30,000 scheduled commitment already stands.
    seed_approved_intent(
        &fx,
        beneficiary_id,
        "30000.0000",
        "2026-06-17",
        fx.cash_account_id,
    )
    .await;
    let item = seed_ap_item(&fx, "30000.0000", "2026-06-21", "USD").await;

    let sug = committed(
        &service::propose_suggestion(
            &fx.harness.registry,
            &fx.owner_ctx,
            "sug-over",
            SuggestionSpec {
                kind: "SCHEDULE_PAYMENT".into(),
                forecast_run_id: None,
                party_id: fx.vendor_id,
                beneficiary_id,
                funding_account_id: fx.cash_account_id,
                value_date: context::AccountingDate::parse("2026-06-22").unwrap(),
                targets: vec![st::PaymentTarget {
                    open_item_id: item,
                    amount: Decimal::new(30000, 0),
                }],
                note: None,
            },
        )
        .await,
    );
    let err = service::apply_suggestion(
        &fx.harness.registry,
        &fx.owner_ctx,
        "sug-apply-over",
        ApplySpec {
            suggestion_id: Uuid::parse_str(sug["suggestion_id"].as_str().unwrap()).unwrap(),
            connector: st::IntentConnector::Sandbox,
            ttl_secs: None,
        },
    )
    .await;
    // 50,000 confirmed − 30,000 already scheduled = 20,000 < 30,000 → deny.
    let reason = denied(&err, "FORBIDDEN");
    assert!(reason.contains("insufficient_confirmed_funds"), "{reason}");
}

#[tokio::test]
async fn x02_apply_requires_declared_funding_account() {
    let Some(fx) = fixture().await else {
        return;
    };
    declare_usd_cash(&fx).await;
    let beneficiary_id = register_beneficiary(&fx).await;
    let item = seed_ap_item(&fx, "100.0000", "2026-06-20", "USD").await;
    // Fund from an UNDECLARED account — treasury only covers declared cash.
    let sug = committed(
        &service::propose_suggestion(
            &fx.harness.registry,
            &fx.owner_ctx,
            "sug-undeclared",
            SuggestionSpec {
                kind: "SCHEDULE_PAYMENT".into(),
                forecast_run_id: None,
                party_id: fx.vendor_id,
                beneficiary_id,
                funding_account_id: fx.ap_account_id,
                value_date: context::AccountingDate::parse("2026-06-20").unwrap(),
                targets: vec![st::PaymentTarget {
                    open_item_id: item,
                    amount: Decimal::new(100, 0),
                }],
                note: None,
            },
        )
        .await,
    );
    let err = service::apply_suggestion(
        &fx.harness.registry,
        &fx.owner_ctx,
        "sug-apply-undeclared",
        ApplySpec {
            suggestion_id: Uuid::parse_str(sug["suggestion_id"].as_str().unwrap()).unwrap(),
            connector: st::IntentConnector::Sandbox,
            ttl_secs: None,
        },
    )
    .await;
    denied(&err, "FORBIDDEN");
}

// ---------------------------------------------------------------------------
// 5. capability gates + replay
// ---------------------------------------------------------------------------

#[tokio::test]
async fn x02_capability_gates_hold() {
    let Some(fx) = fixture().await else {
        return;
    };
    // DATA_ENTRY lacks policy:manage — cannot declare cash mappings.
    let err = service::declare_cash_account(
        &fx.harness.registry,
        &fx.denied_ctx,
        "decl-denied",
        CashAccountSpec {
            cash_key: "operating".into(),
            account_id: fx.cash_account_id,
            bank_account_id: None,
            role: "OPERATING_CASH".into(),
            currency: context::CurrencyCode::parse("USD").unwrap(),
            restricted_amount: Decimal::ZERO,
            restricted_reason: None,
            status: "ACTIVE".into(),
        },
    )
    .await;
    denied(&err, "FORBIDDEN");

    declare_usd_cash(&fx).await;

    // DATA_ENTRY lacks audit:read — cannot read positions or forecasts.
    let err = service::cash_positions(
        &fx.harness.registry,
        &fx.denied_ctx,
        fx.entity_id,
        fx.book_id,
    )
    .await;
    match err {
        Err(e) => assert_eq!(e.code(), "FORBIDDEN"),
        Ok(_) => panic!("positions readable without audit:read"),
    }

    // The auditor reads positions and runs forecasts (report:export) but
    // cannot move money or change config.
    let pos = service::cash_positions(
        &fx.harness.registry,
        &fx.auditor_ctx,
        fx.entity_id,
        fx.book_id,
    )
    .await;
    assert!(pos.is_ok(), "{pos:?}");
    let run = service::run_forecast(
        &fx.harness.registry,
        &fx.auditor_ctx,
        "fc-auditor",
        ForecastSpec {
            as_of: context::AccountingDate::parse(AS_OF).unwrap(),
            source_max_age_secs: 86_400,
            notes: None,
        },
    )
    .await;
    assert!(run.is_ok(), "{run:?}");

    let err = service::register_assumption(
        &fx.harness.registry,
        &fx.auditor_ctx,
        "asm-auditor",
        AssumptionSpec {
            kind: "EXPECTED_INFLOW".into(),
            amount: Decimal::new(1, 0),
            currency: context::CurrencyCode::parse("USD").unwrap(),
            expected_date: context::AccountingDate::parse("2026-06-20").unwrap(),
            source_label: "x".into(),
            source_as_of: context::AccountingDate::parse("2026-06-14").unwrap(),
            party_id: None,
            note: None,
        },
    )
    .await;
    denied(&err, "FORBIDDEN");

    // And a suggestion apply needs payment:prepare — the auditor lacks it.
    let beneficiary_id = register_beneficiary(&fx).await;
    let item = seed_ap_item(&fx, "100.0000", "2026-06-20", "USD").await;
    let sug = committed(
        &service::propose_suggestion(
            &fx.harness.registry,
            &fx.owner_ctx,
            "sug-cap",
            SuggestionSpec {
                kind: "SCHEDULE_PAYMENT".into(),
                forecast_run_id: None,
                party_id: fx.vendor_id,
                beneficiary_id,
                funding_account_id: fx.cash_account_id,
                value_date: context::AccountingDate::parse("2026-06-20").unwrap(),
                targets: vec![st::PaymentTarget {
                    open_item_id: item,
                    amount: Decimal::new(100, 0),
                }],
                note: None,
            },
        )
        .await,
    );
    let err = service::apply_suggestion(
        &fx.harness.registry,
        &fx.auditor_ctx,
        "sug-apply-cap",
        ApplySpec {
            suggestion_id: Uuid::parse_str(sug["suggestion_id"].as_str().unwrap()).unwrap(),
            connector: st::IntentConnector::Sandbox,
            ttl_secs: None,
        },
    )
    .await;
    denied(&err, "FORBIDDEN");
}

#[tokio::test]
async fn x02_replay_same_key_returns_same_receipt() {
    let Some(fx) = fixture().await else {
        return;
    };
    declare_usd_cash(&fx).await;
    let exec = service::run_forecast(
        &fx.harness.registry,
        &fx.owner_ctx,
        "fc-replay",
        ForecastSpec {
            as_of: context::AccountingDate::parse(AS_OF).unwrap(),
            source_max_age_secs: 86_400,
            notes: None,
        },
    )
    .await
    .expect("first run");
    let first_id = match &exec {
        Execution::Committed { receipt, .. } => receipt.command_id,
        Execution::Replay { .. } => panic!("first call should commit"),
    };
    let replay = service::run_forecast(
        &fx.harness.registry,
        &fx.owner_ctx,
        "fc-replay",
        ForecastSpec {
            as_of: context::AccountingDate::parse(AS_OF).unwrap(),
            source_max_age_secs: 86_400,
            notes: None,
        },
    )
    .await
    .expect("replay");
    match replay {
        Execution::Replay { receipt, .. } => {
            assert_eq!(receipt.command_id, first_id);
        }
        Execution::Committed { .. } => panic!("second call should replay"),
    }
    assert_eq!(
        count_where(&fx, "treasury_forecast_runs", "WHERE 1=1").await,
        1
    );
}

// ---------------------------------------------------------------------------
// 6. scenario evaluation — separate store, never blended, never a guarantee
// ---------------------------------------------------------------------------

#[tokio::test]
async fn x02_scenario_evaluation_separate_and_labeled() {
    let Some(fx) = fixture().await else {
        return;
    };
    declare_usd_cash(&fx).await;
    seed_ar_item(&fx, "7000.0000", "2026-06-25", "USD").await;
    let run = committed(
        &service::run_forecast(
            &fx.harness.registry,
            &fx.owner_ctx,
            "fc-base",
            ForecastSpec {
                as_of: context::AccountingDate::parse(AS_OF).unwrap(),
                source_max_age_secs: 86_400,
                notes: None,
            },
        )
        .await,
    );
    let run_id = Uuid::parse_str(run["forecast_run_id"].as_str().unwrap()).unwrap();
    let base_digest = run["projection_digest"].as_str().unwrap().to_string();
    let base_lines = query_value(
        &fx,
        &format!(
            "SELECT COUNT(*)::text AS v FROM {} WHERE forecast_run_id = '{run_id}'",
            fx.tenant.table("treasury_forecast_lines")
        ),
    )
    .await;

    let eval = committed(
        &service::evaluate_scenario(
            &fx.harness.registry,
            &fx.owner_ctx,
            "scen-1",
            ScenarioSpec {
                base_run_id: run_id,
                label: "receipt-slip-20".into(),
                model: ScenarioModel {
                    receipt_haircut_percent: Decimal::new(20, 0),
                    payment_delay_weeks: 1,
                    extra_outflows: vec![ScenarioOutflow {
                        week_index: 2,
                        amount: Decimal::new(8000, 0),
                        note: "payroll catch-up".into(),
                    }],
                },
            },
        )
        .await,
    );
    assert_eq!(
        eval["model_kind"].as_str().unwrap(),
        "SCENARIO_DETERMINISTIC_OVERLAY"
    );
    assert_eq!(
        eval["disclosure"].as_str().unwrap(),
        "UNCERTAINTY_ESTIMATE_NOT_A_GUARANTEE"
    );
    assert!(!eval["calibrated"].as_bool().unwrap());
    assert_eq!(eval["base_run_id"].as_str().unwrap(), run_id.to_string());

    // The deterministic run is untouched — scenario output never blends in.
    let run_after = committed(
        &service::run_forecast(
            &fx.harness.registry,
            &fx.owner_ctx,
            "fc-base-after",
            ForecastSpec {
                as_of: context::AccountingDate::parse(AS_OF).unwrap(),
                source_max_age_secs: 86_400,
                notes: None,
            },
        )
        .await,
    );
    assert_eq!(
        run_after["projection_digest"].as_str().unwrap(),
        base_digest
    );
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT COUNT(*)::text AS v FROM {} WHERE forecast_run_id = '{run_id}'",
                fx.tenant.table("treasury_forecast_lines")
            ),
        )
        .await,
        base_lines
    );

    // Scenario weeks diverge (haircut + delay + extra outflow) and carry
    // the no-guarantee marker on every week.
    let weeks = eval["weeks"].as_array().unwrap();
    assert_eq!(weeks.len(), 13);
    assert!(weeks
        .iter()
        .all(|w| w["disclosure"].as_str().unwrap() == "UNCERTAINTY_ESTIMATE_NOT_A_GUARANTEE"));
    // Receipt haircut: expected_in week1 is 7000*0.8 = 5600.
    assert_eq!(weeks[1]["expected_in"].as_str().unwrap(), "5600.0000");
    // Extra outflow lands on week 2.
    assert_eq!(weeks[2]["extra_out"].as_str().unwrap(), "8000.0000");
}

// ---------------------------------------------------------------------------
// 7. multi-currency fold + unconverted disclosure
// ---------------------------------------------------------------------------

#[tokio::test]
async fn x02_unconverted_currency_disclosed_never_silent() {
    let Some(fx) = fixture().await else {
        return;
    };
    // Declare a EUR cash account — no fx rate exists, so it can never
    // silently enter the functional totals.
    committed(
        &service::declare_cash_account(
            &fx.harness.registry,
            &fx.owner_ctx,
            "decl-eur",
            CashAccountSpec {
                cash_key: "reserve-eur".into(),
                account_id: fx.reserve_account_id,
                bank_account_id: None,
                role: "RESTRICTED_CASH".into(),
                currency: context::CurrencyCode::parse("EUR").unwrap(),
                restricted_amount: Decimal::ZERO,
                restricted_reason: None,
                status: "ACTIVE".into(),
            },
        )
        .await,
    );
    // EUR balance on 1010 via journal lines (native EUR 20,000, functional
    // EUR too — treat functional_ cols as EUR here).
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    let journal_id = Uuid::new_v4();
    ht.exec(&format!(
        "INSERT INTO book_journals \
         (id, book_id, entity_id, fiscal_period_id, head_seq, accounting_date, \
          description, source_event_id, command_id) \
         VALUES ('{journal_id}', '{}', '{}', '{}', 2, '{AS_OF}', 'eur opening', \
          '{}', '{}')",
        fx.book_id,
        fx.entity_id,
        fx.june_period_id,
        Uuid::new_v4(),
        Uuid::new_v4()
    ))
    .await
    .expect("eur journal");
    ht.exec(&format!(
        "INSERT INTO book_journal_lines \
         (id, journal_id, book_id, ordinal, account_id, account_number, \
          accounting_date, debit_amount, credit_amount, currency, \
          functional_debit, functional_credit, functional_currency, source_event_id) \
         VALUES ('{}', '{journal_id}', '{}', 1, '{}', '{RESERVE_ACCOUNT}', '{AS_OF}', \
          '20000.0000', '0.0000', 'EUR', '40000.0000', '0.0000', 'USD', '{}')",
        Uuid::new_v4(),
        fx.book_id,
        fx.reserve_account_id,
        Uuid::new_v4()
    ))
    .await
    .expect("eur line");
    ht.commit().await.expect("commit");
    declare_usd_cash(&fx).await;
    seed_ar_item(&fx, "1000.0000", "2026-06-20", "EUR").await;

    let run = committed(
        &service::run_forecast(
            &fx.harness.registry,
            &fx.owner_ctx,
            "fc-eur",
            ForecastSpec {
                as_of: context::AccountingDate::parse(AS_OF).unwrap(),
                source_max_age_secs: 86_400,
                notes: None,
            },
        )
        .await,
    );
    // Functional totals are USD-only; the EUR account's book balance IS
    // confirmed (book_journals carry functional amounts directly) —
    // 50,000 USD + 40,000 functional from the EUR journal = 90,000.
    assert_eq!(run["opening"]["confirmed"].as_str().unwrap(), "90000.0000");
    // The EUR receivable has no stored rate → disclosed, never blended.
    let unconv = run["manifest"]["unconverted"].as_array().unwrap();
    assert!(
        unconv
            .iter()
            .any(|u| u["currency"].as_str().unwrap() == "EUR"
                && u["state"].as_str().unwrap() == "EXPECTED_IN"),
        "{unconv:?}"
    );
    assert_eq!(run["weeks"][0]["expected_in"].as_str().unwrap(), "0.0000");

    // Per-account position still shows the EUR account's own currency
    // truthfully (native balance, not folded into USD).
    let pos = service::cash_positions(
        &fx.harness.registry,
        &fx.owner_ctx,
        fx.entity_id,
        fx.book_id,
    )
    .await
    .expect("positions");
    let eur = pos["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["currency"].as_str().unwrap() == "EUR")
        .expect("eur account row");
    assert_eq!(eur["book_balance"].as_str().unwrap(), "20000.0000");
    assert_eq!(
        eur["book_balance_functional"].as_str().unwrap(),
        "40000.0000"
    );
}

#[tokio::test]
async fn x02_fx_folds_with_stored_rate_provenance() {
    let Some(fx) = fixture().await else {
        return;
    };
    declare_usd_cash(&fx).await;
    // Stored rate: EUR→USD at 2.0 on the as_of date (FEED version).
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    let version_id = Uuid::new_v4();
    ht.exec(&format!(
        "INSERT INTO fx_rate_versions \
         (rate_version_id, entity_id, source, source_name, version_label, \
          effective_date, created_command_id) \
         VALUES ('{version_id}', '{}', 'FEED', 'ecb', 'fx-{AS_OF}', '{AS_OF}', '{}')",
        fx.entity_id,
        Uuid::new_v4()
    ))
    .await
    .expect("version seed");
    ht.exec(&format!(
        "INSERT INTO fx_rates \
         (rate_id, rate_version_id, entity_id, base_currency, quote_currency, \
          rate, value_date, created_command_id) \
         VALUES ('{}', '{version_id}', '{}', 'EUR', 'USD', '2.000000000000', '{AS_OF}', '{}')",
        Uuid::new_v4(),
        fx.entity_id,
        Uuid::new_v4()
    ))
    .await
    .expect("rate seed");
    ht.commit().await.expect("commit");
    seed_ar_item(&fx, "1000.0000", "2026-06-20", "EUR").await;

    let run = committed(
        &service::run_forecast(
            &fx.harness.registry,
            &fx.owner_ctx,
            "fc-fx",
            ForecastSpec {
                as_of: context::AccountingDate::parse(AS_OF).unwrap(),
                source_max_age_secs: 86_400,
                notes: None,
            },
        )
        .await,
    );
    // EUR 1,000 × 2.0 = USD 2,000 — due 6-20 sits in the current week's
    // remainder, which folds into week 1's expected_in; the manifest
    // carries the bound rate provenance.
    assert_eq!(
        run["weeks"][1]["expected_in"].as_str().unwrap(),
        "2000.0000"
    );
    let fx_prov = run["manifest"]["fx_provenance"].as_array().unwrap();
    assert!(
        fx_prov
            .iter()
            .any(|p| p["base_currency"].as_str().unwrap() == "EUR"
                && p["rate_version_id"].as_str().unwrap() == version_id.to_string()),
        "{fx_prov:?}"
    );
    assert!(run["manifest"]["unconverted"]
        .as_array()
        .unwrap()
        .is_empty());
}

// ---------------------------------------------------------------------------
// 8. assumption lifecycle + withdraw exclusion
// ---------------------------------------------------------------------------

#[tokio::test]
async fn x02_withdrawn_assumption_never_folds() {
    let Some(fx) = fixture().await else {
        return;
    };
    declare_usd_cash(&fx).await;
    let asm = committed(
        &service::register_assumption(
            &fx.harness.registry,
            &fx.owner_ctx,
            "asm-wd",
            AssumptionSpec {
                kind: "EXPECTED_INFLOW".into(),
                amount: Decimal::new(8000, 0),
                currency: context::CurrencyCode::parse("USD").unwrap(),
                expected_date: context::AccountingDate::parse("2026-06-18").unwrap(),
                source_label: "plan-v1".into(),
                source_as_of: context::AccountingDate::parse("2026-06-14").unwrap(),
                party_id: None,
                note: None,
            },
        )
        .await,
    );
    let assumption_id: Uuid = asm["assumption_id"].as_str().unwrap().parse().unwrap();
    committed(
        &service::withdraw_assumption(
            &fx.harness.registry,
            &fx.owner_ctx,
            "asm-wd-2",
            WithdrawSpec {
                assumption_id,
                note: Some("plan superseded".into()),
            },
        )
        .await,
    );
    let run = committed(
        &service::run_forecast(
            &fx.harness.registry,
            &fx.owner_ctx,
            "fc-wd",
            ForecastSpec {
                as_of: context::AccountingDate::parse(AS_OF).unwrap(),
                source_max_age_secs: 86_400,
                notes: None,
            },
        )
        .await,
    );
    assert_eq!(run["weeks"][0]["expected_in"].as_str().unwrap(), "0.0000");
    // The withdrawn assumption is still disclosed on the manifest —
    // recorded, never silently dropped.
    let listed: Vec<String> = run["manifest"]["assumptions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["assumption_id"].as_str().unwrap().to_string())
        .collect();
    assert!(listed.contains(&assumption_id.to_string()));
    let row = run["manifest"]["assumptions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["assumption_id"].as_str().unwrap() == assumption_id.to_string())
        .unwrap();
    assert_eq!(row["status"].as_str().unwrap(), "WITHDRAWN");
}

/// An account that is no longer counted leaves the position and the opening
/// balance: the latest revision decides, never the one that counted it.
#[tokio::test]
async fn x02_account_no_longer_counted_leaves_the_position() {
    let Some(fx) = fixture().await else {
        return;
    };
    declare_usd_cash(&fx).await;
    let position = || {
        service::cash_positions(
            &fx.harness.registry,
            &fx.owner_ctx,
            fx.entity_id,
            fx.book_id,
        )
    };
    let counted = position().await.expect("position");
    assert_eq!(counted["accounts"].as_array().unwrap().len(), 1);

    let declare = |key: &'static str, status: &'static str| {
        service::declare_cash_account(
            &fx.harness.registry,
            &fx.owner_ctx,
            key,
            CashAccountSpec {
                cash_key: "operating".into(),
                account_id: fx.cash_account_id,
                bank_account_id: Some(fx.bank_conn_id),
                role: "OPERATING_CASH".into(),
                currency: context::CurrencyCode::parse("USD").unwrap(),
                restricted_amount: Decimal::ZERO,
                restricted_reason: None,
                status: status.into(),
            },
        )
    };
    committed(&declare("decl-stop", "SUSPENDED").await);
    let left = position().await.expect("position");
    assert!(left["accounts"].as_array().unwrap().is_empty(), "{left}");
    assert_eq!(left["totals"]["confirmed"]["booked"], "0.0000");
    let run = committed(
        &service::run_forecast(
            &fx.harness.registry,
            &fx.owner_ctx,
            "fc-stopped",
            ForecastSpec {
                as_of: context::AccountingDate::parse(AS_OF).unwrap(),
                source_max_age_secs: 86_400,
                notes: None,
            },
        )
        .await,
    );
    assert_eq!(run["manifest"]["opening"]["confirmed"], "0.0000");

    // Counted again under the same key, it is back once.
    committed(&declare("decl-again", "ACTIVE").await);
    let back = position().await.expect("position");
    assert_eq!(back["accounts"].as_array().unwrap().len(), 1);
    assert_eq!(back["totals"]["confirmed"], counted["totals"]["confirmed"]);
}
