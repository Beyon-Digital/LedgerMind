//! E01 real-Postgres proofs for the FX lane (handoff §14.1 normative,
//! §25 acceptance): stored rate provenance (`fx.rates.publish` /
//! `fx.rates.manual`) binds every conversion to the exact version used;
//! `fx.receipt.record`/`fx.payment.record` book transaction-currency
//! money through the C05 payment spine with functional journals and
//! append-only `fx_conversions` legs; `fx.unapplied.apply` and
//! `fx.allocation.reverse` reprice residual movement at the settlement's
//! bound rate; `fx.revaluation.run`/`reverse` produce the versioned
//! schedule.
//!
//! Normative fixture: functional USD; 100 EUR invoice bound at 2.0000 →
//! AR 200 USD carry; settle at 2.1000 → DR bank 210 / CR AR 200 / CR FX
//! gain 10. A duplicate settlement recognizes NOTHING again; a partial
//! settlement clears proportional carry and parks a deterministic
//! residual; a missing rate blocks (`RATE_REQUIRED`) or needs an
//! approved manual rate; a feed update never rewrites posted rows;
//! replay binds the stored version, never today's rate; revaluation
//! + reversal are versioned schedule rows, never history edits.
//!
//! `#[path]`-include of the module's own `mod.rs` — identical bytes to
//! the post-wiring build. The tenant DDL applied is the byte-identical
//! `fx::ddl::TENANT_DDL` proposed for the tenant_template migration.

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
    pub mod commands {
        pub use core_lib::finance::commands::*;
    }
    pub mod posting {
        pub use core_lib::finance::posting::*;
    }
    pub mod workflow {
        pub use core_lib::finance::workflow::*;
    }
    pub mod jobs {
        pub use core_lib::finance::jobs::*;
    }
    pub mod evidence {
        pub use core_lib::finance::evidence::*;
    }
    pub mod commercial {
        pub mod master_data {
            pub use core_lib::finance::commercial::master_data::*;
        }
        pub mod documents {
            pub use core_lib::finance::commercial::documents::*;
        }
    }
    pub mod receivables {
        pub use core_lib::finance::receivables::*;
    }
    pub mod payables {
        pub use core_lib::finance::payables::*;
    }
    pub mod settlements {
        pub use core_lib::finance::settlements::*;
    }
    /// The included fx tree sees itself through `crate::finance::fx::*`
    /// — map that to the `#[path]`-included module below, like the
    /// post-wiring crate.
    pub mod fx {
        #[allow(unused_imports)]
        pub use crate::fx::*;
    }
}

#[allow(dead_code)]
#[path = "../../src/finance/fx/mod.rs"]
pub mod fx;

use std::str::FromStr;

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, Statement};
use uuid::Uuid;

use core_lib::finance::authorization;
use core_lib::finance::commands::envelope::{CommandEnvelope, PostingScope};
use core_lib::finance::commands::uow::{self, Execution};
use core_lib::finance::context;
use core_lib::finance::context::values::CurrencyCode;
use core_lib::finance::context::AccountingDate;
use core_lib::finance::receivables;
use core_lib::finance::{identity, settlements};
use core_lib::workspaces::OWNER_SCOPES;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};

use core_lib::finance::settlements::types::PaymentTarget;
use fx::service;
use fx::types::*;

fn skip() -> bool {
    common::docker_tests_disabled()
}

const POST_DATE: &str = "2026-06-15";
const ISSUE_DATE: &str = "2026-06-01";
const BANK: &str = "1000";
const AR_CONTROL: &str = "1200";
const AP_CONTROL: &str = "2100";
const REVENUE: &str = "4000";
const EXPENSE: &str = "5000";
const TAX_PAYABLE: &str = "2300";
const TAX_RECEIVABLE: &str = "1400";
const CUSTOMER_ADVANCE: &str = "2200";
const VENDOR_ADVANCE: &str = "1500";
const FX_GAIN: &str = "6300";
const FX_LOSS: &str = "6400";
const FX_UNREAL_GAIN: &str = "6301";
const FX_UNREAL_LOSS: &str = "6401";

fn d(raw: &str) -> Decimal {
    Decimal::from_str(raw).unwrap()
}

fn date(raw: &str) -> AccountingDate {
    AccountingDate::parse(raw).unwrap()
}

// ---------------------------------------------------------------------------
// fixture — the C05 kernel stack + the fx DDL under test; a CUSTOMER party,
// a VENDOR party, FX role mappings, one owner + one approver principal.
// ---------------------------------------------------------------------------

struct Fx {
    harness: FinanceHarness,
    tenant: TenantFixture,
    entity_id: Uuid,
    book_id: Uuid,
    customer_id: Uuid,
    bank_account_id: Uuid,
    owner_ctx: authorization::ResolvedExecutionContext,
    approver_ctx: authorization::ResolvedExecutionContext,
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
    let approver = Uuid::new_v4();
    catalog_insert_user(&harness, owner).await;
    catalog_insert_user(&harness, approver).await;
    catalog_assign(
        &harness,
        owner,
        tenant.tenant_id,
        "COMPANY_OWNER",
        &scopes_sql(&[OWNER_SCOPES, &["invoice:approve"]].concat()),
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
    // The E01 bytes-under-test — same file as the proposed migration.
    ht.exec(fx::ddl::TENANT_DDL).await.expect("fx ddl");

    let year = context::create_fiscal_year(
        &ht.tx,
        &context::NewFiscalYear {
            book_id: book.id,
            code: "FY26".into(),
            start_date: date("2026-01-01"),
            end_date: date("2027-01-01"),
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
                start_date: date(start),
                end_date: date(end),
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
         ('6300','FX gain realized','REVENUE',0,true), \
         ('6301','FX gain unrealized','REVENUE',0,true), \
         ('6400','FX loss realized','EXPENSE',0,true), \
         ('6401','FX loss unrealized','EXPENSE',0,true)",
    )
    .await
    .expect("chart seed");

    ht.exec(
        "INSERT INTO tax_codes (code, name, jurisdiction, inclusive, components, is_active) \
         VALUES \
         ('TEST_PROFILE','Test profile 20','US',false,'[{\"name\":\"TP\",\"rate\":\"20\",\"account_number\":\"2300\"}]',true)",
    )
    .await
    .expect("tax codes seed");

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

    let bank_account_id: Uuid = ht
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
        ("FX_GAIN_REALIZED", FX_GAIN),
        ("FX_LOSS_REALIZED", FX_LOSS),
        ("FX_UNREALIZED_GAIN", FX_UNREAL_GAIN),
        ("FX_UNREALIZED_LOSS", FX_UNREAL_LOSS),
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
            correlation_id: Some("corr-e01".into()),
            causation_id: None,
        },
    )
    .await
    .expect("owner ctx");
    let approver_ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&approver.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: Some(book.id),
            correlation_id: Some("corr-e01-approver".into()),
            causation_id: None,
        },
    )
    .await
    .expect("approver ctx");

    Some(Fx {
        harness,
        tenant,
        entity_id: mapped.entity_id,
        book_id: book.id,
        customer_id,
        bank_account_id,
        owner_ctx,
        approver_ctx,
    })
}

async fn catalog_insert_user(h: &FinanceHarness, user: Uuid) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@fx.test','!external-auth','','') \
             ON CONFLICT (id) DO NOTHING"
        ))
        .await
        .expect("catalog user");
}

fn scopes_sql(scopes: &[&str]) -> String {
    scopes
        .iter()
        .map(|s| format!("'{s}'"))
        .collect::<Vec<_>>()
        .join(",")
}

async fn catalog_assign(
    h: &FinanceHarness,
    user: Uuid,
    tenant_id: Uuid,
    role: &str,
    scopes_csv: &str,
) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.tenant_assignments \
             (user_id,tenant_id,assigned_role,granted_scopes) \
             VALUES ('{user}','{tenant_id}','{role}',\
             ARRAY[{scopes_csv}]::text[])"
        ))
        .await
        .expect("catalog assign");
}

// ---------------------------------------------------------------------------
// command + SQL helpers
// ---------------------------------------------------------------------------

/// A bare `Invocation` for fixture-level composition inside `ht.tx` —
/// the same shape `uow::execute` passes its handler.
fn inv(
    f: &Fx,
    ctx: &authorization::ResolvedExecutionContext,
    command_type: &str,
    posting_date: AccountingDate,
) -> uow::Invocation {
    uow::Invocation {
        context: ctx.clone(),
        envelope: CommandEnvelope {
            command_type: command_type.to_string(),
            contract_version: 1,
            idempotency_key: format!("{command_type}:{}", Uuid::new_v4()),
            entity_id: ctx.entity_id(),
            book_id: Some(f.book_id),
            target: None,
            payload: serde_json::json!({}),
            source_refs: vec![],
            correlation_id: None,
            causation_id: None,
            approval_id: None,
            policy_revision: None,
            claim_id: None,
            posting: Some(PostingScope {
                accounting_date: posting_date,
                book_ids: vec![f.book_id],
            }),
        },
        command_id: Uuid::new_v4(),
        payload_digest: String::new(),
        claim: None,
    }
}

async fn publish_feed(f: &Fx, label: &str, effective: &str, rate: &str) -> Uuid {
    let exec = service::publish_rates(
        &f.harness.registry,
        &f.owner_ctx,
        &format!("pub-{label}-{}", Uuid::new_v4()),
        RatePublishSpec {
            source_name: "ecb".into(),
            version_label: label.into(),
            effective_date: date(effective),
            lines: vec![RateLine {
                base_currency: "EUR".into(),
                quote_currency: "USD".into(),
                rate: Decimal::from_str(rate).unwrap(),
                value_date: date(effective),
            }],
            note: Some("fixture".into()),
        },
    )
    .await
    .expect("publish rates");
    match exec {
        Execution::Committed { receipt, .. } => {
            let result = receipt.result.expect("publish result");
            Uuid::parse_str(result["rate_version_id"].as_str().unwrap()).unwrap()
        }
        _ => panic!("publish should commit"),
    }
}

/// Compose the wired issue path inside one tx: convert the calculated
/// document at the bound rate, post the functional journal, insert the
/// transaction-currency open item, bind the ISSUE conversion leg.
/// Returns `(open_item_id, journal_id, functional_gross)`.
async fn issue_invoice(
    f: &Fx,
    doc_ref: &str,
    gross: &str,
    tx_currency: &str,
    bound_version: Option<Uuid>,
    posted: &str,
    due: &str,
) -> (Uuid, Uuid, Decimal) {
    let ht = f.harness.begin_tx(&f.tenant).await;
    let tx = &ht.tx;
    let iv = inv(f, &f.owner_ctx, "test.issue", date(posted));
    let currency = CurrencyCode::parse(tx_currency).unwrap();
    let functional = CurrencyCode::parse("USD").unwrap();
    let bound = fx::rates::require_bound(
        tx,
        &f.entity_id,
        &currency,
        &functional,
        bound_version,
        &date(posted),
    )
    .await
    .expect("bound rate");

    let calc = core_lib::finance::commercial::documents::calc::CalculatedDocument {
        lines: vec![
            core_lib::finance::commercial::documents::calc::CalculatedLine {
                line_key: "l1".into(),
                extended: d(gross),
                line_discount: Decimal::ZERO,
                doc_discount_share: Decimal::ZERO,
                tax_base: d(gross),
                net: d(gross),
                tax: Decimal::ZERO,
                gross: d(gross),
                charge_basis: core_lib::finance::commercial::documents::calc::ChargeBasis::Supplier,
                self_assessed: Decimal::ZERO,
                tax_code: None,
                tax_mode_applied: None,
                components: vec![],
            },
        ],
        extended_total: d(gross),
        discount_total: Decimal::ZERO,
        net_total: d(gross),
        tax_total: Decimal::ZERO,
        gross_total: d(gross),
        self_assessed_total: Decimal::ZERO,
        residual_net: Decimal::ZERO,
        residuals: vec![],
    };
    let header_id = Uuid::new_v4();
    let item_id = Uuid::new_v4();

    // Journal first — DR AR control at functional gross, CR revenue at
    // functional net (the no-tax plan leg the wired path posts).
    let provisional = Uuid::new_v4();
    let conv = fx::issue::convert_document(&calc, currency, &bound, provisional)
        .expect("convert document");
    let lines = vec![
        serde_json::json!({
            "account_number": AR_CONTROL,
            "debit": core_lib::render::format_money(&conv.calc.gross_total),
            "credit": "0.0000",
        }),
        serde_json::json!({
            "account_number": REVENUE,
            "debit": "0.0000",
            "credit": core_lib::render::format_money(&conv.calc.net_total),
        }),
    ];
    let (journal_id, _num) = core_lib::finance::commercial::documents::posting::commit_journal(
        tx,
        &iv,
        f.book_id,
        &date(posted),
        &format!("fx issue {doc_ref}"),
        lines,
        &format!("issue:{header_id}#journal"),
    )
    .await
    .expect("issue journal");
    let conv = fx::issue::convert_document(&calc, currency, &bound, journal_id)
        .expect("convert document bound");

    // The open item FKs to a real header — insert the issued row the
    // wired path would have written (header totals stay transaction
    // currency; the journal + carry carry functional).
    ht.tx
        .execute(Statement::from_sql_and_values(
            sea_orm::DbBackend::Postgres,
            "INSERT INTO commercial_headers_v2 \
             (header_id, entity_id, document_kind, status, party_id, book_id, \
              temporary_ref, document_number, accounting_date, issue_date, \
              due_date, currency, extended_total, net_total, tax_total, \
              gross_total, journal_id, created_command_id, created_by_kind, \
              created_by_id) \
             VALUES ($1::uuid,$2::uuid,'INVOICE','ISSUED',$3::uuid,$4::uuid,\
              $5,$6,$7::date,$8::date,$9::date,$10,$11::numeric,$12::numeric,\
              $13::numeric,$14::numeric,$15::uuid,$16::uuid,'USER',$17::uuid)",
            vec![
                header_id.to_string().into(),
                f.entity_id.to_string().into(),
                f.customer_id.to_string().into(),
                f.book_id.to_string().into(),
                doc_ref.into(),
                doc_ref.into(),
                posted.into(),
                posted.into(),
                due.into(),
                tx_currency.into(),
                gross.into(),
                gross.into(),
                "0.0000".into(),
                gross.into(),
                journal_id.to_string().into(),
                iv.command_id.to_string().into(),
                iv.command_id.to_string().into(),
            ],
        ))
        .await
        .expect("header insert");

    receivables::rows::insert_open_item(
        tx,
        &f.entity_id,
        &receivables::types::OpenItem {
            open_item_id: item_id,
            entity_id: f.entity_id,
            origin_header_id: header_id,
            party_id: f.customer_id,
            book_id: f.book_id,
            document_number: doc_ref.into(),
            currency: tx_currency.into(),
            original_amount: d(gross),
            posted_date: date(posted),
            due_date: date(due),
            early_discount_percent: None,
            early_discount_before: None,
            control_account_id: account_id(tx, AR_CONTROL).await,
            control_account_number: AR_CONTROL.into(),
            issue_journal_id: journal_id,
            snapshot_digest: format!("snap-{header_id}"),
            lifecycle: receivables::types::OpenItemLifecycle::Open,
            dispute_state: receivables::types::DisputeState::None,
            dispute_reason: None,
            dispute_work_item_id: None,
            promised_date: None,
            promise_note: None,
            allocated_total: Decimal::ZERO,
            open_amount: d(gross),
            event_seq: 1,
            settled_at: None,
            closed_at: None,
            closed_command_id: None,
            close_kind: None,
            created_command_id: iv.command_id,
            created_at: None,
            updated_at: None,
            row_version: 1,
        },
    )
    .await
    .expect("open item insert");

    fx::carry::bind_issue(
        tx,
        &iv,
        &f.book_id,
        &bound,
        &conv,
        &item_id,
        &header_id,
        &date(posted),
    )
    .await
    .expect("bind issue");

    let functional_gross = conv.functional_gross;
    ht.commit().await.expect("issue commit");
    (item_id, journal_id, functional_gross)
}

async fn account_id(tx: &sea_orm::DatabaseTransaction, number: &str) -> Uuid {
    tx.query_one(Statement::from_string(
        sea_orm::DbBackend::Postgres,
        format!("SELECT id::text AS v FROM chart_of_accounts WHERE account_number='{number}'"),
    ))
    .await
    .expect("account lookup")
    .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
    .map(|s| Uuid::parse_str(&s).unwrap())
    .expect("account row")
}

/// Journal legs for a journal id — `(account_number, debit, credit)`
/// ordered by ordinal.
async fn journal_legs(f: &Fx, journal_id: Uuid) -> Vec<(String, Decimal, Decimal)> {
    let pool = f.harness.pool_conn().await;
    let rows = pool
        .query_all(Statement::from_sql_and_values(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT account_number, debit_amount::text AS d, credit_amount::text AS c \
                 FROM {}.book_journal_lines WHERE journal_id = $1::uuid ORDER BY ordinal",
                f.tenant.schema
            ),
            vec![journal_id.to_string().into()],
        ))
        .await
        .expect("journal legs");
    rows.iter()
        .map(|r| {
            (
                r.try_get::<String>("", "account_number").unwrap(),
                Decimal::from_str(&r.try_get::<String>("", "d").unwrap()).unwrap(),
                Decimal::from_str(&r.try_get::<String>("", "c").unwrap()).unwrap(),
            )
        })
        .collect()
}

/// All conversion legs for one subject, newest last.
async fn conversions(
    f: &Fx,
    subject_id: Uuid,
) -> Vec<(String, String, Decimal, Decimal, Decimal, String)> {
    let pool = f.harness.pool_conn().await;
    let rows = pool
        .query_all(Statement::from_sql_and_values(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT purpose, rate_version_id::text AS rv, \
                 item_carry_delta::text AS cd, advance_delta::text AS ad, \
                 recognized::text AS r, rate_id::text AS rid \
                 FROM {}.fx_conversions WHERE subject_id = $1::uuid \
                 ORDER BY created_at, conversion_id",
                f.tenant.schema
            ),
            vec![subject_id.to_string().into()],
        ))
        .await
        .expect("conversions");
    rows.iter()
        .map(|r| {
            (
                r.try_get::<String>("", "purpose").unwrap(),
                r.try_get::<String>("", "rv").unwrap(),
                Decimal::from_str(&r.try_get::<String>("", "cd").unwrap()).unwrap(),
                Decimal::from_str(&r.try_get::<String>("", "ad").unwrap()).unwrap(),
                Decimal::from_str(&r.try_get::<String>("", "r").unwrap()).unwrap(),
                r.try_get::<String>("", "rid").unwrap(),
            )
        })
        .collect()
}

/// The item's derived functional carry.
async fn carry_of(f: &Fx, item_id: Uuid) -> Decimal {
    let ht = f.harness.begin_tx(&f.tenant).await;
    let c = fx::carry::current(&ht.tx, &item_id).await.expect("carry");
    ht.commit().await.expect("carry commit");
    c
}

fn receipt_spec(
    f: &Fx,
    source_ref: &str,
    amount: &str,
    targets: Vec<PaymentTarget>,
) -> FxRecordSpec {
    FxRecordSpec {
        source_ref: source_ref.into(),
        amount: d(amount),
        currency: "EUR".into(),
        party_id: f.customer_id,
        book_id: f.book_id,
        funding_account_id: f.bank_account_id,
        accounting_date: date(POST_DATE),
        channel: settlements::types::PaymentChannel::Manual,
        evidence_id: None,
        provider_source: None,
        beneficiary_id: None,
        rate_version_id: None,
        targets,
    }
}

fn execution_result(exec: Execution) -> serde_json::Value {
    match exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => {
            receipt.result.expect("receipt result")
        }
    }
}

// ---------------------------------------------------------------------------
// §14.1 normative — the baseline fixture end-to-end
// ---------------------------------------------------------------------------

/// 100 EUR @2.0000 → AR 200 USD carry; settle @2.1000 → DR bank 210 /
/// CR AR 200 / CR FX gain 10; conversion rows bind the two versions.
#[tokio::test]
async fn baseline_settlement_recognizes_ten() {
    if skip() {
        return;
    }
    let f = fixture("fx-baseline").await.expect("fixture");

    let v1 = publish_feed(&f, "2026-06-01", "2026-06-01", "2.0000").await;
    let (item_id, _issue_journal, functional_gross) = issue_invoice(
        &f,
        "INV-EUR-1",
        "100.0000",
        "EUR",
        Some(v1),
        ISSUE_DATE,
        "2026-07-01",
    )
    .await;
    assert_eq!(functional_gross, d("200.0000"));

    let v2 = publish_feed(&f, "2026-06-15", "2026-06-15", "2.1000").await;
    let exec = service::record_receipt(
        &f.harness.registry,
        &f.owner_ctx,
        &format!("rcpt-{}", Uuid::new_v4()),
        FxRecordSpec {
            rate_version_id: Some(v2),
            ..receipt_spec(
                &f,
                "wire-1",
                "100.0000",
                vec![PaymentTarget {
                    open_item_id: item_id,
                    amount: d("100.0000"),
                }],
            )
        },
    )
    .await
    .expect("receipt");
    let result = execution_result(exec);
    assert_eq!(result["deduplicated"], false);
    assert_eq!(result["realized_fx"], "10.0000");
    let journal_id = Uuid::parse_str(result["journal_id"].as_str().unwrap()).unwrap();

    let legs = journal_legs(&f, journal_id).await;
    assert_eq!(
        legs,
        vec![
            (BANK.into(), d("210.0000"), d("0.0000")),
            (AR_CONTROL.into(), d("0.0000"), d("200.0000")),
            (FX_GAIN.into(), d("0.0000"), d("10.0000")),
        ]
    );

    // The item's carry is fully cleared; its conversion spine shows the
    // ISSUE bind at v1 and the SETTLE clear at v2.
    assert_eq!(carry_of(&f, item_id).await, Decimal::ZERO);
    let legs = conversions(
        &f,
        result["allocations"][0]["allocation_id"]
            .as_str()
            .unwrap()
            .parse::<Uuid>()
            .unwrap(),
    )
    .await;
    assert_eq!(legs.len(), 1);
    assert_eq!(legs[0].0, "SETTLE");
    assert_eq!(legs[0].1, v2.to_string());
    assert_eq!(legs[0].2, d("-200.0000"));
    assert_eq!(legs[0].4, d("10.0000"));
}

/// A replayed settlement (same natural key, new command key) recognizes
/// NOTHING again — no second journal, no second conversion leg.
#[tokio::test]
async fn duplicate_settlement_recognizes_nothing() {
    if skip() {
        return;
    }
    let f = fixture("fx-dupe").await.expect("fixture");
    let v1 = publish_feed(&f, "2026-06-01", "2026-06-01", "2.0000").await;
    let (item_id, _, _) = issue_invoice(
        &f,
        "INV-EUR-2",
        "100.0000",
        "EUR",
        Some(v1),
        ISSUE_DATE,
        "2026-07-01",
    )
    .await;
    publish_feed(&f, "2026-06-15", "2026-06-15", "2.1000").await;

    let spec = receipt_spec(
        &f,
        "wire-dup",
        "100.0000",
        vec![PaymentTarget {
            open_item_id: item_id,
            amount: d("100.0000"),
        }],
    );
    let first = execution_result(
        service::record_receipt(
            &f.harness.registry,
            &f.owner_ctx,
            &format!("r1-{}", Uuid::new_v4()),
            spec.clone(),
        )
        .await
        .expect("first"),
    );
    assert_eq!(first["deduplicated"], false);
    let second = execution_result(
        service::record_receipt(
            &f.harness.registry,
            &f.owner_ctx,
            &format!("r2-{}", Uuid::new_v4()),
            spec,
        )
        .await
        .expect("second"),
    );
    assert_eq!(second["deduplicated"], true);
    assert_eq!(second["payment_id"], first["payment_id"]);

    // One settle journal exists; no second conversion legs.
    let pool = f.harness.pool_conn().await;
    let n: i64 = pool
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT COUNT(*)::text AS n FROM {}.book_journals \
                 WHERE description LIKE 'fx receipt wire-dup%'",
                f.tenant.schema
            ),
        ))
        .await
        .expect("journal count")
        .and_then(|r| r.try_get::<String>("", "n").ok())
        .map(|s| s.parse().unwrap())
        .unwrap();
    assert_eq!(n, 1);
}

/// Partial settlement clears proportional carry; the residual parks at
/// the bound rate; the residual apply at the same bound rate carries no
/// further rounding drift — carry ends EXACTLY zero.
#[tokio::test]
async fn partial_settlement_proportional_carry() {
    if skip() {
        return;
    }
    let f = fixture("fx-partial").await.expect("fixture");
    let v1 = publish_feed(&f, "2026-06-01", "2026-06-01", "2.0000").await;
    let (item_id, _, _) = issue_invoice(
        &f,
        "INV-EUR-3",
        "100.0000",
        "EUR",
        Some(v1),
        ISSUE_DATE,
        "2026-07-01",
    )
    .await;
    let v2 = publish_feed(&f, "2026-06-15", "2026-06-15", "2.1000").await;

    // Settle 40 of 100 EUR — carry clears 80 (= 200 × 0.4), alloc_f 84,
    // realized +4; residual 60 EUR parks at v2.
    let r = execution_result(
        service::record_receipt(
            &f.harness.registry,
            &f.owner_ctx,
            &format!("r-{}", Uuid::new_v4()),
            FxRecordSpec {
                rate_version_id: Some(v2),
                ..receipt_spec(
                    &f,
                    "wire-partial",
                    "100.0000",
                    vec![PaymentTarget {
                        open_item_id: item_id,
                        amount: d("40.0000"),
                    }],
                )
            },
        )
        .await
        .expect("partial receipt"),
    );
    assert_eq!(r["realized_fx"], "4.0000");
    assert_eq!(r["unapplied_amount"], "60.0000");
    let payment_id = Uuid::parse_str(r["payment_id"].as_str().unwrap()).unwrap();
    assert_eq!(carry_of(&f, item_id).await, d("120.0000"));

    // Apply the residual — consumed at the PARK rate (2.1000), the item
    // clears its remaining carry exactly.
    let a = execution_result(
        service::apply_unapplied(
            &f.harness.registry,
            &f.owner_ctx,
            &format!("a-{}", Uuid::new_v4()),
            FxUnappliedSpec {
                payment_id,
                book_id: f.book_id,
                expected_version: None,
                targets: vec![PaymentTarget {
                    open_item_id: item_id,
                    amount: d("60.0000"),
                }],
                accounting_date: date("2026-06-16"),
            },
        )
        .await
        .expect("apply"),
    );
    assert_eq!(a["realized_fx"], "6.0000"); // 60×2.1 − 120 = 6
    assert_eq!(carry_of(&f, item_id).await, Decimal::ZERO);
}

/// Missing rate → RATE_REQUIRED; an approved manual rate (provenance
/// recorded) unblocks the same posting.
#[tokio::test]
async fn missing_rate_blocks_then_manual_unblocks() {
    if skip() {
        return;
    }
    let f = fixture("fx-missing").await.expect("fixture");
    let v1 = publish_feed(&f, "2026-06-01", "2026-06-01", "2.0000").await;
    let (item_id, _, _) = issue_invoice(
        &f,
        "INV-EUR-4",
        "100.0000",
        "EUR",
        Some(v1),
        ISSUE_DATE,
        "2026-07-01",
    )
    .await;

    // GBP has NO stored rate at all — the receipt blocks outright
    // (missing rate → RATE_REQUIRED, never a fallback).
    let blocked = service::record_receipt(
        &f.harness.registry,
        &f.owner_ctx,
        &format!("r-{}", Uuid::new_v4()),
        FxRecordSpec {
            currency: "GBP".into(),
            ..receipt_spec(&f, "wire-gbp", "50.0000", vec![])
        },
    )
    .await;
    let err = blocked.expect_err("missing rate must block");
    let cmd = err.into_command();
    assert_eq!(cmd.code(), "RATE_REQUIRED");

    // Approved manual rate — the approver provenance lands on the
    // version row.
    let exec = service::publish_manual_rate(
        &f.harness.registry,
        &f.approver_ctx,
        &format!("m-{}", Uuid::new_v4()),
        ManualRateSpec {
            version_label: "manual-1".into(),
            base_currency: "GBP".into(),
            quote_currency: "USD".into(),
            rate: d("1.3000"),
            effective_date: date("2026-06-15"),
            note: "approved via #fin-ops".into(),
        },
    )
    .await
    .expect("manual rate");
    let result = execution_result(exec);
    let mv = Uuid::parse_str(result["rate_version_id"].as_str().unwrap()).unwrap();
    assert_eq!(result["source"], "MANUAL");

    // The same GBP receipt now settles at the manual rate (no invoice —
    // whole amount parks).
    let r = execution_result(
        service::record_receipt(
            &f.harness.registry,
            &f.owner_ctx,
            &format!("r-{}", Uuid::new_v4()),
            FxRecordSpec {
                currency: "GBP".into(),
                rate_version_id: Some(mv),
                ..receipt_spec(&f, "wire-gbp", "50.0000", vec![])
            },
        )
        .await
        .expect("manual-gated receipt"),
    );
    assert_eq!(r["functional_amount"], "65.0000"); // 50 × 1.3

    // Pinning an existing version that lacks the pair is still
    // RATE_REQUIRED — never a silent cross-version fallback.
    let pinned = service::record_receipt(
        &f.harness.registry,
        &f.owner_ctx,
        &format!("r-{}", Uuid::new_v4()),
        FxRecordSpec {
            currency: "GBP".into(),
            rate_version_id: Some(v1),
            ..receipt_spec(&f, "wire-gbp-2", "10.0000", vec![])
        },
    )
    .await;
    let err = pinned.expect_err("pinned-missing must block");
    assert_eq!(err.into_command().code(), "RATE_REQUIRED");
    let _ = item_id;
}

/// A feed update never rewrites a posted row: the SETTLE leg stays bound
/// to v2's rate row after v3 lands, and a replayed record still answers
/// the first journal.
#[tokio::test]
async fn feed_update_never_rewrites_posted() {
    if skip() {
        return;
    }
    let f = fixture("fx-rewrite").await.expect("fixture");
    let v1 = publish_feed(&f, "2026-06-01", "2026-06-01", "2.0000").await;
    let (item_id, _, _) = issue_invoice(
        &f,
        "INV-EUR-5",
        "100.0000",
        "EUR",
        Some(v1),
        ISSUE_DATE,
        "2026-07-01",
    )
    .await;
    let v2 = publish_feed(&f, "2026-06-15", "2026-06-15", "2.1000").await;
    let r = execution_result(
        service::record_receipt(
            &f.harness.registry,
            &f.owner_ctx,
            &format!("r-{}", Uuid::new_v4()),
            FxRecordSpec {
                rate_version_id: Some(v2),
                ..receipt_spec(
                    &f,
                    "wire-rw",
                    "100.0000",
                    vec![PaymentTarget {
                        open_item_id: item_id,
                        amount: d("100.0000"),
                    }],
                )
            },
        )
        .await
        .expect("settle"),
    );
    let allocation_id: Uuid = r["allocations"][0]["allocation_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    // v3 lands with a different rate — posted facts must not move.
    publish_feed(&f, "2026-06-16", "2026-06-16", "3.0000").await;
    let legs = conversions(&f, allocation_id).await;
    assert_eq!(legs.len(), 1);
    assert_eq!(legs[0].1, v2.to_string());
    assert_eq!(legs[0].4, d("10.0000"));
    assert_eq!(carry_of(&f, item_id).await, Decimal::ZERO);
}

/// A pinned older version binds that exact rate even when a newer
/// effective version exists — replay picks the stored version, never
/// today's.
#[tokio::test]
async fn replay_binds_stored_version_not_today() {
    if skip() {
        return;
    }
    let f = fixture("fx-replay").await.expect("fixture");
    let v1 = publish_feed(&f, "2026-06-01", "2026-06-01", "2.0000").await;
    let (item_id, _, _) = issue_invoice(
        &f,
        "INV-EUR-6",
        "100.0000",
        "EUR",
        Some(v1),
        ISSUE_DATE,
        "2026-07-01",
    )
    .await;
    // Newer version effective before posting.
    publish_feed(&f, "2026-06-10", "2026-06-10", "2.5000").await;

    // A pin to v1 settles at 2.0000 even though 2.5000 is effective.
    let r = execution_result(
        service::record_receipt(
            &f.harness.registry,
            &f.owner_ctx,
            &format!("r-{}", Uuid::new_v4()),
            FxRecordSpec {
                rate_version_id: Some(v1),
                ..receipt_spec(
                    &f,
                    "wire-pin",
                    "100.0000",
                    vec![PaymentTarget {
                        open_item_id: item_id,
                        amount: d("100.0000"),
                    }],
                )
            },
        )
        .await
        .expect("pinned settle"),
    );
    assert_eq!(r["rate_version_id"], v1.to_string());
    assert_eq!(r["realized_fx"], "0.0000"); // settled at the issue rate
    let journal_id = Uuid::parse_str(r["journal_id"].as_str().unwrap()).unwrap();
    let legs = journal_legs(&f, journal_id).await;
    assert_eq!(
        legs,
        vec![
            (BANK.into(), d("200.0000"), d("0.0000")),
            (AR_CONTROL.into(), d("0.0000"), d("200.0000")),
        ]
    );

    // Same-currency money refuses the FX lane — no silent 1:1.
    let res = service::record_receipt(
        &f.harness.registry,
        &f.owner_ctx,
        &format!("r-{}", Uuid::new_v4()),
        FxRecordSpec {
            currency: "USD".into(),
            ..receipt_spec(&f, "wire-usd", "10.0000", vec![])
        },
    )
    .await;
    assert!(res.is_err());
    let err = res.err().unwrap().into_command();
    assert_eq!(err.code(), "FORBIDDEN");
}

/// Versioned revaluation schedule: run @2.1000 after the item carries
/// 120 (60 EUR open after the 40-leg settle), posts DR AR 6 / CR
/// unrealized gain 6, then reversal mirrors it and the lines drop out
/// of carry.
#[tokio::test]
async fn revaluation_versioned_and_reversed() {
    if skip() {
        return;
    }
    let f = fixture("fx-reval").await.expect("fixture");
    let v1 = publish_feed(&f, "2026-06-01", "2026-06-01", "2.0000").await;
    let (item_id, _, _) = issue_invoice(
        &f,
        "INV-EUR-7",
        "100.0000",
        "EUR",
        Some(v1),
        ISSUE_DATE,
        "2026-07-01",
    )
    .await;
    let v2 = publish_feed(&f, "2026-06-15", "2026-06-15", "2.1000").await;
    service::record_receipt(
        &f.harness.registry,
        &f.owner_ctx,
        &format!("r-{}", Uuid::new_v4()),
        FxRecordSpec {
            rate_version_id: Some(v2),
            ..receipt_spec(
                &f,
                "wire-p",
                "40.0000",
                vec![PaymentTarget {
                    open_item_id: item_id,
                    amount: d("40.0000"),
                }],
            )
        },
    )
    .await
    .expect("partial settle");
    assert_eq!(carry_of(&f, item_id).await, d("120.0000"));

    // Revalue at 2026-06-30 in a fresh version at 2.2000.
    let v3 = publish_feed(&f, "2026-06-30", "2026-06-30", "2.2000").await;
    let run = execution_result(
        service::run_revaluation(
            &f.harness.registry,
            &f.owner_ctx,
            &format!("rv-{}", Uuid::new_v4()),
            RevaluationSpec {
                book_id: f.book_id,
                as_of_date: date("2026-06-30"),
                policy_version: "POL-V1".into(),
                rate_version_id: Some(v3),
            },
        )
        .await
        .expect("revaluation run"),
    );
    let run_id = Uuid::parse_str(run["revaluation_id"].as_str().unwrap()).unwrap();
    assert_eq!(run["status"], "POSTED");
    assert_eq!(run["line_count"], 1);
    // carry + adjustment: 60 × 2.2 = 132 vs prior 120 → +12
    assert_eq!(carry_of(&f, item_id).await, d("132.0000"));
    let rjournal = Uuid::parse_str(run["journal_id"].as_str().unwrap()).unwrap();
    let legs = journal_legs(&f, rjournal).await;
    assert_eq!(
        legs,
        vec![
            (AR_CONTROL.into(), d("12.0000"), d("0.0000")),
            (FX_UNREAL_GAIN.into(), d("0.0000"), d("12.0000")),
        ]
    );

    // Rerun is a converge, not a double-post.
    let again = execution_result(
        service::run_revaluation(
            &f.harness.registry,
            &f.owner_ctx,
            &format!("rv-{}", Uuid::new_v4()),
            RevaluationSpec {
                book_id: f.book_id,
                as_of_date: date("2026-06-30"),
                policy_version: "POL-V1".into(),
                rate_version_id: None,
            },
        )
        .await
        .expect("rerun"),
    );
    assert_eq!(again["revaluation_id"], run_id.to_string());
    assert_eq!(again["converged"], true);
    assert_eq!(carry_of(&f, item_id).await, d("132.0000"));

    // Reverse at period open — mirrored journal, carry back to 120.
    let rr = execution_result(
        service::reverse_revaluation(
            &f.harness.registry,
            &f.owner_ctx,
            &format!("rvr-{}", Uuid::new_v4()),
            ReversalSpec {
                revaluation_id: run_id,
                book_id: f.book_id,
                accounting_date: date("2026-07-01"),
                reason: "period open".into(),
            },
        )
        .await
        .expect("reversal"),
    );
    assert_eq!(rr["status"], "REVERSED");
    assert_eq!(carry_of(&f, item_id).await, d("120.0000"));
    let rj = Uuid::parse_str(rr["reversal_journal_id"].as_str().unwrap()).unwrap();
    let legs = journal_legs(&f, rj).await;
    assert_eq!(
        legs,
        vec![
            (FX_UNREAL_GAIN.into(), d("12.0000"), d("0.0000")),
            (AR_CONTROL.into(), d("0.0000"), d("12.0000")),
        ]
    );
}

/// Allocation reversal restores carry and residual at the bound rate —
/// and the mirror journal reverses the realized leg exactly.
#[tokio::test]
async fn allocation_reverse_restores_carry() {
    if skip() {
        return;
    }
    let f = fixture("fx-reverse").await.expect("fixture");
    let v1 = publish_feed(&f, "2026-06-01", "2026-06-01", "2.0000").await;
    let (item_id, _, _) = issue_invoice(
        &f,
        "INV-EUR-8",
        "100.0000",
        "EUR",
        Some(v1),
        ISSUE_DATE,
        "2026-07-01",
    )
    .await;
    let v2 = publish_feed(&f, "2026-06-15", "2026-06-15", "2.1000").await;
    let r = execution_result(
        service::record_receipt(
            &f.harness.registry,
            &f.owner_ctx,
            &format!("r-{}", Uuid::new_v4()),
            FxRecordSpec {
                rate_version_id: Some(v2),
                ..receipt_spec(
                    &f,
                    "wire-rev",
                    "100.0000",
                    vec![PaymentTarget {
                        open_item_id: item_id,
                        amount: d("40.0000"),
                    }],
                )
            },
        )
        .await
        .expect("settle"),
    );
    let allocation_id: Uuid = r["allocations"][0]["allocation_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(carry_of(&f, item_id).await, d("120.0000"));

    let rev = execution_result(
        service::reverse_allocation(
            &f.harness.registry,
            &f.owner_ctx,
            &format!("rr-{}", Uuid::new_v4()),
            FxReverseSpec {
                allocation_id,
                book_id: f.book_id,
                accounting_date: date("2026-06-20"),
            },
        )
        .await
        .expect("reverse"),
    );
    // Carry restored to 200; residual back to 100 EUR (parked at bound
    // 2.1000 → restored 84.0000 functional vs cleared 80 + gain −4).
    assert_eq!(carry_of(&f, item_id).await, d("200.0000"));
    assert_eq!(rev["settlement_residual"], "100.0000");
    let rj = Uuid::parse_str(rev["journal_id"].as_str().unwrap()).unwrap();
    let legs = journal_legs(&f, rj).await;
    assert_eq!(
        legs,
        vec![
            (AR_CONTROL.into(), d("80.0000"), d("0.0000")),
            (FX_GAIN.into(), d("4.0000"), d("0.0000")),
            (CUSTOMER_ADVANCE.into(), d("0.0000"), d("84.0000")),
        ]
    );
}
