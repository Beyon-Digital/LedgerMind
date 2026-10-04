//! E03 real-Postgres proofs for the schedules lane (handoff §14.3
//! normative, §25 acceptance):
//!
//! - scheduled postings carry the `asset+book+period+schedule_version`
//!   occurrence identity — a retry CANNOT repost the same period (replay
//!   binds the recorded receipt, a fresh key is denied);
//! - editing future schedule assumptions produces a NEW schedule version
//!   under a bound approval — already-posted periods are never mutated,
//!   only unposted occurrences are superseded and re-materialized;
//! - leases are gated profiles: a lease bound to a DISABLED (unreviewed)
//!   profile reports FEATURE_UNAVAILABLE — never a generic amortization —
//!   and an unimplemented adapter cannot be conjured by an approval;
//! - disposal posts the exact unwind (acc-dep + proceeds + gain/loss vs
//!   cost) and links the disposal journal back to the acquisition journal
//!   as its reversal-of;
//! - whole-schedule replay is idempotent (`occurrence.post_due` sweep);
//! - accrual settlement posts a reversal occurrence and prepaids run to
//!   completion; impairment posts an approved adjustment without touching
//!   posted history.
//!
//! `#[path]`-include of the module's own `mod.rs` — identical bytes to the
//! post-wiring build. The tenant DDL applied is the byte-identical
//! `assets::ddl::TENANT_DDL` proposed for the tenant_template migration,
//! plus the merged E02 `books::ddl::TENANT_DDL` (treatment maps + effect
//! provenance the lane reuses).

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
    pub mod fx {
        pub use core_lib::finance::fx::*;
    }
    /// The merged E02 lane — schedule occurrences project through its
    /// treatment maps + leg engine.
    pub mod books {
        pub use core_lib::finance::books::*;
    }
    /// The included assets tree sees itself through
    /// `crate::finance::assets::*` — map that to the `#[path]`-included
    /// module below, like the post-wiring crate.
    pub mod assets {
        #[allow(unused_imports)]
        pub use crate::assets::*;
    }
}

#[allow(dead_code)]
#[path = "../../src/finance/assets/mod.rs"]
pub mod assets;

use std::str::FromStr;

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, Statement};
use uuid::Uuid;

use assets::error::AssetsError;
use assets::service;
use assets::types::*;
use core_lib::finance::authorization;
use core_lib::finance::books;
use core_lib::finance::commands::envelope::{CommandEnvelope, CommandTarget};
use core_lib::finance::commands::uow::Execution;
use core_lib::finance::context;
use core_lib::finance::context::AccountingDate;
use core_lib::finance::identity;
use core_lib::workspaces::OWNER_SCOPES;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};

const DEP_EXPENSE: &str = "5500";
const ACC_DEP: &str = "1590";
const ASSET_COST: &str = "1500";
const CLEARING: &str = "2000";
const PREPAID: &str = "1400";
const ACCRUED_LIAB: &str = "2100";
const EXPENSE: &str = "5000";
const IMPAIR_LOSS: &str = "5600";
const LEASE_EXPENSE: &str = "5450";
const LEASE_LIAB: &str = "1700";
const PROCEEDS: &str = "1100";
const GAIN_LOSS: &str = "5700";

fn d(raw: &str) -> Decimal {
    Decimal::from_str(raw).unwrap()
}

fn date(raw: &str) -> AccountingDate {
    AccountingDate::parse(raw).unwrap()
}

fn key(label: &str) -> String {
    format!("{label}:{}", Uuid::new_v4())
}

// ---------------------------------------------------------------------------
// fixture — kernel stack + books DDL + the assets DDL under test; one owner.
// ---------------------------------------------------------------------------

struct Sc {
    harness: FinanceHarness,
    tenant: TenantFixture,
    entity_id: Uuid,
    primary_book: Uuid,
    owner_ctx: authorization::ResolvedExecutionContext,
}

async fn fixture(label: &str) -> Option<Sc> {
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
        &scopes_sql(OWNER_SCOPES),
    )
    .await;

    let mapped = identity::map_existing_tenant(&harness.registry, tenant.tenant_id)
        .await
        .expect("map tenant");

    let ht = harness.begin_tx(&tenant).await;
    let book = context::provision_primary_book(&ht.tx, mapped.entity_id, "GL", "General ledger")
        .await
        .expect("primary book");
    // Merged E02 lane the schedules engine projects through.
    ht.exec(books::ddl::TENANT_DDL).await.expect("books ddl");
    // The E03 bytes-under-test — same file as the proposed migration.
    ht.exec(assets::ddl::TENANT_DDL).await.expect("assets ddl");

    seed_calendar(&ht.tx, book.id).await;
    ht.exec(
        "INSERT INTO chart_of_accounts \
         (account_number, account_name, account_type, current_balance, is_active) \
         VALUES \
         ('1100','Proceeds receivable','ASSET',0,true), \
         ('1400','Prepaid asset','ASSET',0,true), \
         ('1500','Asset cost','ASSET',0,true), \
         ('1590','Accumulated depreciation','ASSET',0,true), \
         ('1700','Lease liability','LIABILITY',0,true), \
         ('2000','Acquisition clearing','LIABILITY',0,true), \
         ('2100','Accrued liability','LIABILITY',0,true), \
         ('5000','Expense','EXPENSE',0,true), \
         ('5450','Lease expense','EXPENSE',0,true), \
         ('5500','Depreciation expense','EXPENSE',0,true), \
         ('5600','Impairment loss','EXPENSE',0,true), \
         ('5700','Disposal gain/loss','EQUITY',0,true), \
         ('6000','Opening equity','EQUITY',0,true)",
    )
    .await
    .expect("chart seed");
    ht.commit().await.expect("fixture commit");

    let owner_ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&owner.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: Some(book.id),
            correlation_id: Some("corr-e03".into()),
            causation_id: None,
        },
    )
    .await
    .expect("owner ctx");

    Some(Sc {
        harness,
        tenant,
        entity_id: mapped.entity_id,
        primary_book: book.id,
        owner_ctx,
    })
}

/// Fiscal year + monthly periods June–September 2026 on a book.
async fn seed_calendar(tx: &sea_orm::DatabaseTransaction, book_id: Uuid) {
    let year = context::create_fiscal_year(
        tx,
        &context::NewFiscalYear {
            book_id,
            code: "FY2026".into(),
            start_date: date("2026-01-01"),
            end_date: date("2027-01-01"),
        },
    )
    .await
    .expect("fiscal year");
    for (seq, name, start, end) in [
        (5, "2026-05", "2026-05-01", "2026-06-01"),
        (6, "2026-06", "2026-06-01", "2026-07-01"),
        (7, "2026-07", "2026-07-01", "2026-08-01"),
        (8, "2026-08", "2026-08-01", "2026-09-01"),
        (9, "2026-09", "2026-09-01", "2026-10-01"),
        (10, "2026-10", "2026-10-01", "2026-11-01"),
    ] {
        context::create_fiscal_period(
            tx,
            &context::NewFiscalPeriod {
                fiscal_year_id: year.id,
                book_id,
                seq,
                name: name.into(),
                start_date: date(start),
                end_date: date(end),
            },
        )
        .await
        .expect("fiscal period");
    }
}

async fn catalog_insert_user(h: &FinanceHarness, user: Uuid) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@sc.test','!external-auth','','') \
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
// fixture helpers — secondary books, maps, approvals, probes
// ---------------------------------------------------------------------------

async fn create_secondary(f: &Sc, code: &str, currency: &str) -> Uuid {
    let exec = books::service::create_secondary_book(
        &f.harness.registry,
        &f.owner_ctx,
        &key(&format!("create-secondary-{code}")),
        books::types::SecondaryBookSpec {
            code: code.into(),
            name: format!("{code} book"),
            currency: currency.into(),
            policy_version: "ifrs-2026".into(),
        },
    )
    .await
    .expect("create secondary");
    match exec {
        Execution::Committed { receipt, .. } => {
            let result = receipt.result.expect("create result");
            Uuid::parse_str(result["book_id"].as_str().unwrap()).unwrap()
        }
        _ => panic!("create should commit"),
    }
}

/// An initialized SECONDARY book with its own seeded calendar.
async fn initialized_secondary(f: &Sc, code: &str, currency: &str) -> Uuid {
    let book_id = create_secondary(f, code, currency).await;
    {
        let ht = f.harness.begin_tx(&f.tenant).await;
        seed_calendar(&ht.tx, book_id).await;
        ht.commit().await.expect("secondary calendar");
    }
    let approval_id = Uuid::new_v4();
    let spec = books::types::InitializeSpec {
        book_id,
        procedure: "DECLARED_OPENING".into(),
        procedure_version: "1".into(),
        source_ref: "manifest://reviewed-tb-2026-06".into(),
        opening_date: date("2026-06-15"),
        opening_lines: vec![],
        approval_id,
        correlation_id: None,
        causation_id: None,
    };
    let payload = books::init::initialize_payload(&spec);
    let bound_digest = books::init::initialize_bound_digest(&payload);
    let pool = f.harness.pool_conn().await;
    pool.execute_unprepared(&format!(
        "INSERT INTO {} \
         (approval_id, entity_id, book_id, operation, contract_version, \
         bound_digest, source_kind, source_id, source_version, \
         approver_spec, expires_at, requester, state, decided_at) \
         VALUES ('{}','{}','{}','books.initialize',1,'{bound_digest}',\
         'BOOK','{}',{},'{{}}'::jsonb,NOW() + interval '1 day',\
         '{{\"kind\":\"USER\",\"id\":\"{}\"}}'::jsonb,'APPROVED',NOW())",
        f.tenant.table("approvals"),
        approval_id,
        f.entity_id,
        f.primary_book,
        book_id,
        1,
        f.owner_ctx.principal().id(),
    ))
    .await
    .expect("init approval");
    let exec =
        books::service::initialize_book(&f.harness.registry, &f.owner_ctx, &key("init"), spec)
            .await
            .expect("initialize");
    match exec {
        Execution::Committed { .. } => book_id,
        _ => panic!("initialize should commit"),
    }
}

/// Activate a treatment map covering the given books for `source_kind`.
async fn activate_map(f: &Sc, source_kind: &str, books: &[Uuid]) -> Uuid {
    let rules = books
        .iter()
        .enumerate()
        .map(|(i, b)| books::types::TreatmentRuleSpec {
            book_id: *b,
            ordinal: i as i32 + 1,
            treatment: "MIRROR".into(),
            account_map: Default::default(),
        })
        .collect();
    let created = books::service::create_treatment_map(
        &f.harness.registry,
        &f.owner_ctx,
        &key("map-create"),
        books::types::TreatmentMapSpec {
            source_kind: source_kind.into(),
            version: 1,
            name: format!("{source_kind} v1"),
            description: "test map".into(),
            rules,
        },
    )
    .await
    .expect("map create");
    let map_id = match created {
        Execution::Committed { receipt, .. } => {
            let result = receipt.result.expect("map result");
            Uuid::parse_str(result["treatment_map_id"].as_str().unwrap()).unwrap()
        }
        _ => panic!("map create should commit"),
    };
    let exec = books::service::activate_treatment_map(
        &f.harness.registry,
        &f.owner_ctx,
        &key("map-activate"),
        books::types::MapActivateSpec {
            treatment_map_id: map_id,
        },
    )
    .await
    .expect("map activate");
    match exec {
        Execution::Committed { .. } => map_id,
        _ => panic!("map activate should commit"),
    }
}

/// Seed a bound APPROVED approval row (operation + bound_digest + optional
/// source_version), the same direct-fixture pattern E02 uses.
async fn seed_approval(
    f: &Sc,
    approval_id: Uuid,
    operation: &str,
    bound_digest: &str,
    source_id: &str,
    source_version: Option<i64>,
) {
    let pool = f.harness.pool_conn().await;
    let sv = match source_version {
        Some(v) => v.to_string(),
        None => "NULL".into(),
    };
    pool.execute_unprepared(&format!(
        "INSERT INTO {} \
         (approval_id, entity_id, book_id, operation, contract_version, \
         bound_digest, source_kind, source_id, source_version, \
         approver_spec, expires_at, requester, state, decided_at) \
         VALUES ('{}','{}','{}','{}',1,'{}','FA','{}',{},\
         '{{}}'::jsonb,NOW() + interval '1 day',\
         '{{\"kind\":\"USER\",\"id\":\"{}\"}}'::jsonb,'APPROVED',NOW())",
        f.tenant.table("approvals"),
        approval_id,
        f.entity_id,
        f.primary_book,
        operation,
        bound_digest,
        source_id,
        sv,
        f.owner_ctx.principal().id(),
    ))
    .await
    .expect("approval seed");
}

// ---- command helpers ------------------------------------------------------

/// The digest an approval binds — `envelope.payload_digest()` over the
/// exact envelope the service builds (command type, target, approval and
/// payload all covered; key/correlation fields are not digested).
fn env_bound(
    f: &Sc,
    command_type: &str,
    resource_kind: &str,
    resource_id: Uuid,
    approval_id: Uuid,
    payload: serde_json::Value,
) -> String {
    CommandEnvelope {
        command_type: command_type.into(),
        contract_version: CONTRACT_V1,
        idempotency_key: "bound-fixture".into(),
        entity_id: f.entity_id,
        book_id: f.owner_ctx.book_id(),
        target: Some(CommandTarget {
            resource_kind: resource_kind.into(),
            resource_id: resource_id.to_string(),
            expected_version: None,
        }),
        payload,
        source_refs: vec![],
        correlation_id: None,
        causation_id: None,
        approval_id: Some(approval_id),
        policy_revision: None,
        claim_id: None,
        posting: None,
    }
    .payload_digest()
}

fn asset_spec(code: &str, cost: &str, life_months: i32) -> AssetRegisterSpec {
    AssetRegisterSpec {
        code: code.into(),
        description: format!("asset {code}"),
        asset_class: "PPE".into(),
        acquisition_source_kind: "BILL".into(),
        acquisition_source_id: format!("bill-{code}"),
        acquisition_date: date("2026-05-20"),
        capitalization_date: date("2026-06-01"),
        location: "HQ".into(),
        custodian: "ops".into(),
        cost: cost.into(),
        residual_value: "0".into(),
        currency: "USD".into(),
        useful_life_months: life_months,
        method: "STRAIGHT_LINE".into(),
        asset_account: ASSET_COST.into(),
        expense_account: DEP_EXPENSE.into(),
        acc_dep_account: ACC_DEP.into(),
        components: vec![],
        correlation_id: None,
        causation_id: None,
    }
}

async fn register_asset(f: &Sc, spec: AssetRegisterSpec) -> (Uuid, Uuid) {
    let exec = service::register_asset(
        &f.harness.registry,
        &f.owner_ctx,
        &key("asset-register"),
        spec,
    )
    .await
    .expect("register asset");
    match exec {
        Execution::Committed { receipt, .. } => {
            let result = receipt.result.expect("register result");
            (
                Uuid::parse_str(result["asset_id"].as_str().unwrap()).unwrap(),
                Uuid::parse_str(result["schedule_id"].as_str().unwrap()).unwrap(),
            )
        }
        _ => panic!("register should commit"),
    }
}

async fn capitalize(f: &Sc, asset_id: Uuid) -> Execution {
    service::capitalize_asset(
        &f.harness.registry,
        &f.owner_ctx,
        &key("capitalize"),
        CapitalizeSpec {
            asset_id,
            accounting_date: date("2026-06-01"),
            clearing_account: CLEARING.into(),
            rate_version_id: None,
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("capitalize")
}

async fn occurrence_id(f: &Sc, schedule_id: Uuid, seq: i32) -> Uuid {
    let pool = f.harness.pool_conn().await;
    let row = pool
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT occurrence_id::text AS id FROM {} \
                 WHERE schedule_id = '{schedule_id}' AND book_id = '{}' \
                 AND seq = {seq} AND kind = 'CHARGE' AND status = 'PENDING'",
                f.tenant.table("fa_schedule_occurrences"),
                f.primary_book
            ),
        ))
        .await
        .expect("occurrence query")
        .expect("occurrence exists");
    Uuid::parse_str(&row.try_get::<String>("", "id").unwrap()).unwrap()
}

async fn post_occurrence(f: &Sc, occurrence_id: Uuid) -> Result<Execution, AssetsError> {
    service::post_occurrence(
        &f.harness.registry,
        &f.owner_ctx,
        &key("post-occ"),
        OccurrencePostSpec {
            occurrence_id,
            rate_version_id: None,
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
}

async fn post_due(f: &Sc, schedule_id: Uuid, through: &str) -> Result<Execution, AssetsError> {
    service::post_due(
        &f.harness.registry,
        &f.owner_ctx,
        &key("post-due"),
        PostDueSpec {
            schedule_id,
            through_date: date(through),
            rate_version_id: None,
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
}

fn deferral_spec(code: &str, kind: &str, total: &str, months: i32) -> DeferralSpec {
    let (balance, expense) = if kind == "PREPAID" {
        (PREPAID, EXPENSE)
    } else {
        (ACCRUED_LIAB, EXPENSE)
    };
    DeferralSpec {
        kind: kind.into(),
        code: code.into(),
        description: format!("{kind} {code}"),
        source_kind: "CONTRACT".into(),
        source_id: format!("contract-{code}"),
        total_amount: total.into(),
        currency: "USD".into(),
        start_date: date("2026-06-01"),
        period_months: months,
        allocation_basis: "STRAIGHT_LINE".into(),
        balance_account: balance.into(),
        expense_account: expense.into(),
        correlation_id: None,
        causation_id: None,
    }
}

async fn register_deferral(f: &Sc, spec: DeferralSpec) -> (Uuid, Uuid) {
    let exec = service::register_deferral(
        &f.harness.registry,
        &f.owner_ctx,
        &key("deferral-register"),
        spec,
    )
    .await
    .expect("register deferral");
    match exec {
        Execution::Committed { receipt, .. } => {
            let result = receipt.result.expect("register result");
            (
                Uuid::parse_str(result["deferral_id"].as_str().unwrap()).unwrap(),
                Uuid::parse_str(result["schedule_id"].as_str().unwrap()).unwrap(),
            )
        }
        _ => panic!("register should commit"),
    }
}

// ---- SQL probes -----------------------------------------------------------

async fn q1(f: &Sc, sql: &str) -> Option<sea_orm::QueryResult> {
    let pool = f.harness.pool_conn().await;
    pool.query_one(Statement::from_string(
        sea_orm::DbBackend::Postgres,
        sql.to_string(),
    ))
    .await
    .expect("q1")
}

async fn q1_val(f: &Sc, sql: &str, col: &str) -> String {
    q1(f, sql)
        .await
        .and_then(|r| r.try_get::<String>("", col).ok())
        .unwrap()
}

async fn journal_count(f: &Sc, book_id: Uuid) -> i64 {
    q1_val(
        f,
        &format!(
            "SELECT count(*)::text AS n FROM {} WHERE book_id = '{book_id}'",
            f.tenant.table("book_journals")
        ),
        "n",
    )
    .await
    .parse()
    .unwrap()
}

async fn occ_statuses(f: &Sc, schedule_id: Uuid) -> Vec<(String, String)> {
    let pool = f.harness.pool_conn().await;
    pool.query_all(Statement::from_string(
        sea_orm::DbBackend::Postgres,
        format!(
            "SELECT seq::text AS s, status AS t FROM {} \
             WHERE schedule_id = '{schedule_id}' AND book_id = '{}' \
             AND kind = 'CHARGE' ORDER BY seq",
            f.tenant.table("fa_schedule_occurrences"),
            f.primary_book
        ),
    ))
    .await
    .expect("occurrences")
    .iter()
    .map(|r| {
        (
            r.try_get::<String>("", "s").unwrap(),
            r.try_get::<String>("", "t").unwrap(),
        )
    })
    .collect()
}

async fn version_count(f: &Sc, schedule_id: Uuid) -> i64 {
    q1_val(
        f,
        &format!(
            "SELECT count(*)::text AS n FROM {} WHERE schedule_id = '{schedule_id}'",
            f.tenant.table("fa_schedule_versions")
        ),
        "n",
    )
    .await
    .parse()
    .unwrap()
}

async fn journal_lines(f: &Sc, journal_id: Uuid) -> Vec<(String, Decimal, Decimal)> {
    let pool = f.harness.pool_conn().await;
    pool.query_all(Statement::from_string(
        sea_orm::DbBackend::Postgres,
        format!(
            "SELECT account_number AS a, functional_debit::text AS d, \
             functional_credit::text AS c \
             FROM {} WHERE journal_id = '{journal_id}' ORDER BY ordinal",
            f.tenant.table("book_journal_lines")
        ),
    ))
    .await
    .expect("journal lines")
    .iter()
    .map(|r| {
        (
            r.try_get::<String>("", "a").unwrap(),
            Decimal::from_str(&r.try_get::<String>("", "d").unwrap()).unwrap(),
            Decimal::from_str(&r.try_get::<String>("", "c").unwrap()).unwrap(),
        )
    })
    .collect()
}

async fn asset_status(f: &Sc, asset_id: Uuid) -> String {
    q1_val(
        f,
        &format!(
            "SELECT status AS s FROM {} WHERE asset_id = '{asset_id}'",
            f.tenant.table("fa_assets")
        ),
        "s",
    )
    .await
}

async fn schedule_status(f: &Sc, schedule_id: Uuid) -> String {
    q1_val(
        f,
        &format!(
            "SELECT status AS s FROM {} WHERE schedule_id = '{schedule_id}'",
            f.tenant.table("fa_schedules")
        ),
        "s",
    )
    .await
}

async fn posted_total(f: &Sc, schedule_id: Uuid) -> Decimal {
    let s = q1_val(
        f,
        &format!(
            "SELECT COALESCE(sum(amount::numeric),0)::text AS t FROM {} \
             WHERE schedule_id = '{schedule_id}' AND status = 'POSTED' AND kind = 'CHARGE'",
            f.tenant.table("fa_schedule_occurrences")
        ),
        "t",
    )
    .await;
    Decimal::from_str(&s).unwrap()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

/// §14.3 + §25: a retry CANNOT repost the same period — the occurrence
/// identity `(asset, book, period, schedule_version)` dedupes: replaying
/// the command returns the recorded receipt; a fresh key on an already
/// POSTED occurrence is denied, and journal counts never move.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn schedule_retry_cannot_repost_period() {
    let Some(f) = fixture("sched_retry").await else {
        return;
    };
    let usd = initialized_secondary(&f, "MGMT", "USD").await;
    activate_map(&f, "FA_DEPRECIATION", &[f.primary_book, usd]).await;
    activate_map(&f, "FA_ASSET_ACQUISITION", &[f.primary_book, usd]).await;

    let (asset_id, schedule_id) = register_asset(&f, asset_spec("A1", "1200.0000", 2)).await;
    capitalize(&f, asset_id).await;

    let occ = occurrence_id(&f, schedule_id, 1).await;
    let exec = service::post_occurrence(
        &f.harness.registry,
        &f.owner_ctx,
        "occ-post-key-1",
        OccurrencePostSpec {
            occurrence_id: occ,
            rate_version_id: None,
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("first post");
    let command_id_1 = match exec {
        Execution::Committed { receipt, .. } => receipt.command_id,
        _ => panic!("first post should commit"),
    };
    assert_eq!(journal_count(&f, f.primary_book).await, 2); // acquisition + dep 1
    assert_eq!(journal_count(&f, usd).await, 1);

    // Same command key → replay, no re-execution.
    let replay = service::post_occurrence(
        &f.harness.registry,
        &f.owner_ctx,
        "occ-post-key-1",
        OccurrencePostSpec {
            occurrence_id: occ,
            rate_version_id: None,
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("replay");
    match replay {
        Execution::Replay { receipt, .. } => {
            assert_eq!(receipt.command_id, command_id_1)
        }
        Execution::Committed { .. } => panic!("replay must not re-execute"),
    }

    // A different key targeting the same POSTED occurrence is denied.
    let err = post_occurrence(&f, occ).await.expect_err("repost denied");
    assert_eq!(err.code(), "FORBIDDEN");
    assert!(err.reason().contains("occurrence_not_pending"));

    // The schedule identity is the single live anchor per period.
    assert_eq!(journal_count(&f, f.primary_book).await, 2);
    assert_eq!(journal_count(&f, usd).await, 1);
    assert_eq!(
        occ_statuses(&f, schedule_id).await,
        vec![
            ("1".to_string(), "POSTED".to_string()),
            ("2".to_string(), "PENDING".to_string()),
        ]
    );
}

/// §14.3 + §25: changed assumptions preserve posted history — a revision
/// requires a bound approval, supersedes only unposted occurrences, and
/// materializes the new version for the remaining periods. The posted
/// period's journal is never mutated.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn changed_assumptions_preserve_posted_history() {
    let Some(f) = fixture("sched_revise").await else {
        return;
    };
    activate_map(&f, "FA_DEPRECIATION", &[f.primary_book]).await;
    activate_map(&f, "FA_ASSET_ACQUISITION", &[f.primary_book]).await;

    // cost 1200 / life 3 → 400.0000 per period (Jun, Jul, Aug).
    let (asset_id, schedule_id) = register_asset(&f, asset_spec("A2", "1200.0000", 3)).await;
    capitalize(&f, asset_id).await;
    let occ1 = occurrence_id(&f, schedule_id, 1).await;
    post_occurrence(&f, occ1).await.expect("post p1");
    assert_eq!(posted_total(&f, schedule_id).await, d("400.0000"));

    // Unapproved revision → APPROVAL_REQUIRED.
    let spec = ReviseSpec {
        schedule_id,
        approval_id: Uuid::new_v4(),
        residual_value: None,
        remaining_months: Some(4),
        total_amount: None,
        debit_account: None,
        credit_account: None,
        effective_from: date("2026-07-01"),
        reason: "extend life".into(),
        correlation_id: None,
        causation_id: None,
    };
    let err = service::revise_schedule(
        &f.harness.registry,
        &f.owner_ctx,
        &key("revise"),
        spec.clone(),
    )
    .await
    .expect_err("revision needs approval");
    assert_eq!(err.code(), "FORBIDDEN"); // missing approval row → approval_ref_invalid

    // Approved revision: life extends to 4 remaining months; residual 0.
    // Remaining depreciable = 1200 - 400 posted = 800 → 200.0000/period.
    let approval_id = Uuid::new_v4();
    let spec = ReviseSpec {
        approval_id,
        ..spec
    };
    let payload = service::revise_payload(&spec);
    let digest = env_bound(
        &f,
        "assets.schedule.revise",
        "fa_schedules",
        spec.schedule_id,
        approval_id,
        payload,
    );
    seed_approval(
        &f,
        approval_id,
        "assets.schedule.revise",
        &digest,
        &schedule_id.to_string(),
        Some(1),
    )
    .await;
    let exec = service::revise_schedule(&f.harness.registry, &f.owner_ctx, &key("revise"), spec)
        .await
        .expect("revise");
    match exec {
        Execution::Committed { receipt, .. } => {
            let result = receipt.result.expect("revise result");
            assert_eq!(result["new_version"].as_i64().unwrap(), 2);
            assert_eq!(result["superseded_count"].as_i64().unwrap(), 2);
            assert_eq!(result["materialized_count"].as_i64().unwrap(), 4);
        }
        _ => panic!("revise should commit"),
    }
    assert_eq!(version_count(&f, schedule_id).await, 2);

    // Posted history preserved: seq 1 POSTED under v1, seqs 2+3 SUPERSEDED
    // under v1, and v2 carries the unposted periods with the new amount.
    let rows = occ_statuses(&f, schedule_id).await;
    assert_eq!(
        rows,
        vec![
            ("1".to_string(), "POSTED".to_string()),
            ("2".to_string(), "SUPERSEDED".to_string()),
            ("3".to_string(), "SUPERSEDED".to_string()),
            ("4".to_string(), "PENDING".to_string()),
            ("5".to_string(), "PENDING".to_string()),
            ("6".to_string(), "PENDING".to_string()),
            ("7".to_string(), "PENDING".to_string()),
        ]
    );
    // The v1 journal is untouched.
    let j1: String = q1_val(
        &f,
        &format!(
            "SELECT journal_id::text AS j FROM {} WHERE schedule_id = '{schedule_id}' \
             AND seq = 1 AND status = 'POSTED'",
            f.tenant.table("fa_schedule_occurrences")
        ),
        "j",
    )
    .await;
    let lines = journal_lines(&f, Uuid::parse_str(&j1).unwrap()).await;
    assert_eq!(lines.len(), 2);
    assert_eq!(
        lines[0],
        (DEP_EXPENSE.to_string(), d("400.0000"), Decimal::ZERO)
    );
    assert_eq!(
        lines[1],
        (ACC_DEP.to_string(), Decimal::ZERO, d("400.0000"))
    );

    // Posting the first unposted period uses the NEW version's amount.
    let occ4 = occurrence_id(&f, schedule_id, 4).await;
    post_occurrence(&f, occ4).await.expect("post under v2");
    let j2: String = q1_val(
        &f,
        &format!(
            "SELECT journal_id::text AS j FROM {} WHERE occurrence_id = '{occ4}'",
            f.tenant.table("fa_schedule_occurrences")
        ),
        "j",
    )
    .await;
    let lines = journal_lines(&f, Uuid::parse_str(&j2).unwrap()).await;
    assert_eq!(
        lines[0],
        (DEP_EXPENSE.to_string(), d("200.0000"), Decimal::ZERO)
    );
    assert_eq!(posted_total(&f, schedule_id).await, d("600.0000"));
}

/// §14.3 + §25: leases are gated profiles — a DISABLED profile reports
/// FEATURE_UNAVAILABLE (never a generic amortization), enabling requires a
/// bound approval + review binding, and an unimplemented adapter cannot be
/// approved into existence.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unreviewed_lease_profile_reports_disabled() {
    let Some(f) = fixture("sched_lease").await else {
        return;
    };
    activate_map(&f, "FA_LEASE", &[f.primary_book]).await;

    // Register a STRAIGHTLINE profile (DISABLED by construction) and an
    // unimplemented-adapter profile.
    let straight = service::create_lease_profile(
        &f.harness.registry,
        &f.owner_ctx,
        &key("profile"),
        LeaseProfileSpec {
            code: "OPERATING_STRAIGHTLINE".into(),
            adapter: "STRAIGHTLINE".into(),
            capabilities: serde_json::json!({"straightline_expense": true}),
            description: "operating lease level expense".into(),
        },
    )
    .await
    .expect("create profile");
    let profile_id = match straight {
        Execution::Committed { receipt, .. } => {
            Uuid::parse_str(receipt.result.unwrap()["profile_id"].as_str().unwrap()).unwrap()
        }
        _ => panic!("create should commit"),
    };
    let unsupported = service::create_lease_profile(
        &f.harness.registry,
        &f.owner_ctx,
        &key("profile"),
        LeaseProfileSpec {
            code: "IFRS16_FINANCE".into(),
            adapter: "IFRS16_FINANCE".into(),
            capabilities: serde_json::json!({}),
            description: "finance lease — not implemented".into(),
        },
    )
    .await
    .expect("create unsupported profile");
    let unsupported_id = match unsupported {
        Execution::Committed { receipt, .. } => {
            Uuid::parse_str(receipt.result.unwrap()["profile_id"].as_str().unwrap()).unwrap()
        }
        _ => panic!("create should commit"),
    };
    for (pid, status) in [(profile_id, "DISABLED"), (unsupported_id, "DISABLED")] {
        assert_eq!(
            q1_val(
                &f,
                &format!(
                    "SELECT status AS s FROM {} WHERE profile_id = '{pid}'",
                    f.tenant.table("fa_lease_profiles")
                ),
                "s",
            )
            .await,
            status
        );
    }

    // Register a lease bound to the DISABLED profile — activation must
    // report the profile as disabled, not silently amortize.
    let lease = service::register_lease(
        &f.harness.registry,
        &f.owner_ctx,
        &key("lease"),
        LeaseSpec {
            code: "L1".into(),
            description: "office lease".into(),
            lessor: "lessor-co".into(),
            contract_ref: "contract-l1".into(),
            commencement_date: date("2026-06-01"),
            term_months: 4,
            payment_amount: "500.0000".into(),
            payment_frequency_months: 1,
            discount_rate: "0.05000000".into(),
            currency: "USD".into(),
            features: serde_json::json!({"modification": false, "term_change": false, "early_termination": false, "variable_payments": false}),
            profile_id: Some(profile_id),
            expense_account: LEASE_EXPENSE.into(),
            liability_account: LEASE_LIAB.into(),
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("register lease");
    let lease_id = match lease {
        Execution::Committed { receipt, .. } => {
            Uuid::parse_str(receipt.result.unwrap()["lease_id"].as_str().unwrap()).unwrap()
        }
        _ => panic!("register should commit"),
    };

    let err = service::activate_lease(
        &f.harness.registry,
        &f.owner_ctx,
        &key("activate"),
        LeaseActivateSpec { lease_id },
    )
    .await
    .expect_err("disabled profile must deny activation");
    assert_eq!(err.code(), "FEATURE_UNAVAILABLE");
    assert!(err.reason().contains("lease_profile_disabled"));

    // The unimplemented adapter cannot be enabled even with a bound
    // approval — approval never conjures missing code.
    let approval_id = Uuid::new_v4();
    let spec = LeaseProfileEnableSpec {
        profile_id: unsupported_id,
        review_evidence_ref: "fixture://ifrs16-review".into(),
        review_digest: "aa".repeat(32),
        approval_id,
    };
    let payload = service::enable_profile_payload(&spec);
    seed_approval(
        &f,
        approval_id,
        "assets.lease.profile.enable",
        &env_bound(
            &f,
            "assets.lease.profile.enable",
            "fa_lease_profiles",
            spec.profile_id,
            approval_id,
            payload,
        ),
        &unsupported_id.to_string(),
        Some(1),
    )
    .await;
    let err =
        service::enable_lease_profile(&f.harness.registry, &f.owner_ctx, &key("enable"), spec)
            .await
            .expect_err("unimplemented adapter denied");
    assert_eq!(err.code(), "FEATURE_UNAVAILABLE");
    assert!(err.reason().contains("adapter_not_implemented"));

    // Properly enable the STRAIGHTLINE profile under approval + review.
    let approval_id = Uuid::new_v4();
    let spec = LeaseProfileEnableSpec {
        profile_id,
        review_evidence_ref: "fixture://operating-review".into(),
        review_digest: "bb".repeat(32),
        approval_id,
    };
    let payload = service::enable_profile_payload(&spec);
    seed_approval(
        &f,
        approval_id,
        "assets.lease.profile.enable",
        &env_bound(
            &f,
            "assets.lease.profile.enable",
            "fa_lease_profiles",
            spec.profile_id,
            approval_id,
            payload,
        ),
        &profile_id.to_string(),
        Some(1),
    )
    .await;
    service::enable_lease_profile(&f.harness.registry, &f.owner_ctx, &key("enable"), spec)
        .await
        .expect("enable");
    assert_eq!(
        q1_val(
            &f,
            &format!(
                "SELECT status AS s FROM {} WHERE profile_id = '{profile_id}'",
                f.tenant.table("fa_lease_profiles")
            ),
            "s",
        )
        .await,
        "ENABLED"
    );

    // Now activation materializes the schedule via the gated adapter and
    // occurrences post.
    service::activate_lease(
        &f.harness.registry,
        &f.owner_ctx,
        &key("activate"),
        LeaseActivateSpec { lease_id },
    )
    .await
    .expect("activate");
    let schedule_id: String = q1_val(
        &f,
        &format!(
            "SELECT schedule_id::text AS s FROM {} WHERE lease_id = '{lease_id}'",
            f.tenant.table("fa_leases")
        ),
        "s",
    )
    .await;
    let sid = Uuid::parse_str(&schedule_id).unwrap();
    let exec = post_due(&f, sid, "2026-10-31").await.expect("post due");
    match exec {
        Execution::Committed { receipt, .. } => {
            assert_eq!(receipt.result.unwrap()["posted"].as_i64().unwrap(), 4);
        }
        _ => panic!("post_due should commit"),
    }
    assert_eq!(journal_count(&f, f.primary_book).await, 4);
}

/// §14.3 + §25: disposal posts the exact unwind — acc-dep + proceeds +
/// loss vs cost — marks the asset DISPOSED, terminates the schedule, and
/// links each book's disposal journal to that book's acquisition journal
/// (`reverses_journal_id` on `fa_journal_links`).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn disposal_links_reversal_correctly() {
    let Some(f) = fixture("sched_dispose").await else {
        return;
    };
    activate_map(&f, "FA_DEPRECIATION", &[f.primary_book]).await;
    activate_map(&f, "FA_ASSET_ACQUISITION", &[f.primary_book]).await;
    activate_map(&f, "FA_DISPOSAL", &[f.primary_book]).await;

    let (asset_id, schedule_id) = register_asset(&f, asset_spec("A3", "1200.0000", 3)).await;
    let cap = capitalize(&f, asset_id).await;
    let acq_journal = match cap {
        Execution::Committed { receipt, .. } => {
            let result = receipt.result.unwrap();
            Uuid::parse_str(result["journals"][0]["journal_id"].as_str().unwrap()).unwrap()
        }
        _ => panic!("capitalize should commit"),
    };
    let occ1 = occurrence_id(&f, schedule_id, 1).await;
    post_occurrence(&f, occ1).await.expect("post p1");
    // NBV = 1200 - 400 = 800; proceeds 500 → loss 300.
    let approval_id = Uuid::new_v4();
    let spec = DisposeSpec {
        asset_id,
        disposal_date: date("2026-07-15"),
        proceeds: "500.0000".into(),
        proceeds_account: PROCEEDS.into(),
        gain_loss_account: GAIN_LOSS.into(),
        approval_id,
        rate_version_id: None,
        correlation_id: None,
        causation_id: None,
    };
    let payload = service::dispose_payload(&spec);
    let asset_version: i64 = q1_val(
        &f,
        &format!(
            "SELECT row_version::text AS v FROM {} WHERE asset_id = '{asset_id}'",
            f.tenant.table("fa_assets")
        ),
        "v",
    )
    .await
    .parse()
    .unwrap();
    seed_approval(
        &f,
        approval_id,
        "assets.asset.dispose",
        &env_bound(
            &f,
            "assets.asset.dispose",
            "fa_assets",
            spec.asset_id,
            approval_id,
            payload,
        ),
        &asset_id.to_string(),
        Some(asset_version),
    )
    .await;
    let exec = service::dispose_asset(&f.harness.registry, &f.owner_ctx, &key("dispose"), spec)
        .await
        .expect("dispose");
    let disposal_journal = match exec {
        Execution::Committed { receipt, .. } => {
            let result = receipt.result.unwrap();
            Uuid::parse_str(result["journals"][0]["journal_id"].as_str().unwrap()).unwrap()
        }
        _ => panic!("dispose should commit"),
    };

    let lines = journal_lines(&f, disposal_journal).await;
    assert_eq!(
        lines,
        vec![
            (ACC_DEP.to_string(), d("400.0000"), Decimal::ZERO),
            (PROCEEDS.to_string(), d("500.0000"), Decimal::ZERO),
            (GAIN_LOSS.to_string(), d("300.0000"), Decimal::ZERO),
            (ASSET_COST.to_string(), Decimal::ZERO, d("1200.0000")),
        ]
    );
    assert_eq!(asset_status(&f, asset_id).await, "DISPOSED");
    assert_eq!(schedule_status(&f, schedule_id).await, "TERMINATED");
    assert_eq!(
        occ_statuses(&f, schedule_id).await,
        vec![
            ("1".to_string(), "POSTED".to_string()),
            ("2".to_string(), "SUPERSEDED".to_string()),
            ("3".to_string(), "SUPERSEDED".to_string()),
        ]
    );
    // The disposal journal links back to the acquisition journal.
    let link: String = q1_val(
        &f,
        &format!(
            "SELECT reverses_journal_id::text AS r FROM {} \
             WHERE journal_id = '{disposal_journal}' AND link_kind = 'DISPOSAL'",
            f.tenant.table("fa_journal_links")
        ),
        "r",
    )
    .await;
    assert_eq!(link, acq_journal.to_string());
}

/// §14.3 + §25: replay of the whole schedule is idempotent — the due sweep
/// posts each pending occurrence exactly once, skips already-posted rows,
/// and command-level replay returns the recorded receipt.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn whole_schedule_replay_idempotent() {
    let Some(f) = fixture("sched_replay").await else {
        return;
    };
    let usd = initialized_secondary(&f, "MGMT", "USD").await;
    activate_map(&f, "FA_DEPRECIATION", &[f.primary_book, usd]).await;
    activate_map(&f, "FA_ASSET_ACQUISITION", &[f.primary_book, usd]).await;

    let (asset_id, schedule_id) = register_asset(&f, asset_spec("A4", "600.0000", 2)).await;
    capitalize(&f, asset_id).await;

    let first = service::post_due(
        &f.harness.registry,
        &f.owner_ctx,
        "due-key-1",
        PostDueSpec {
            schedule_id,
            through_date: date("2026-10-31"),
            rate_version_id: None,
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("first sweep");
    let command_id_1 = match first {
        Execution::Committed { receipt, .. } => {
            assert_eq!(
                receipt.result.as_ref().unwrap()["posted"].as_i64().unwrap(),
                4
            );
            receipt.command_id
        }
        _ => panic!("sweep should commit"),
    };
    // acquisition + 2 periods = 3 journals per book.
    assert_eq!(journal_count(&f, f.primary_book).await, 3);
    assert_eq!(journal_count(&f, usd).await, 3);

    // Same key → replay verbatim.
    let replay = service::post_due(
        &f.harness.registry,
        &f.owner_ctx,
        "due-key-1",
        PostDueSpec {
            schedule_id,
            through_date: date("2026-10-31"),
            rate_version_id: None,
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("replay");
    match replay {
        Execution::Replay { receipt, .. } => assert_eq!(receipt.command_id, command_id_1),
        Execution::Committed { .. } => panic!("replay must not re-execute"),
    }

    // Fresh key — the sweep is idempotent at the row level: zero posted.
    let exec = post_due(&f, schedule_id, "2026-10-31")
        .await
        .expect("sweep 2");
    match exec {
        Execution::Committed { receipt, .. } => {
            assert_eq!(receipt.result.unwrap()["posted"].as_i64().unwrap(), 0);
        }
        _ => panic!("sweep 2 should commit"),
    }
    assert_eq!(journal_count(&f, f.primary_book).await, 3);
    assert_eq!(journal_count(&f, usd).await, 3);
    assert_eq!(schedule_status(&f, schedule_id).await, "COMPLETE");
    assert_eq!(posted_total(&f, schedule_id).await, d("1200.0000"));
}

/// Accrual settlement posts a REVERSAL occurrence releasing the accrued
/// balance and terminates the schedule; prepaids run to COMPLETE when the
/// final occurrence posts.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn accrual_settlement_and_prepaid_completion() {
    let Some(f) = fixture("sched_deferral").await else {
        return;
    };
    activate_map(&f, "FA_ACCRUAL", &[f.primary_book]).await;
    activate_map(&f, "FA_PREPAID", &[f.primary_book]).await;
    activate_map(&f, "FA_SETTLEMENT", &[f.primary_book]).await;

    // Accrual: 900 over 3 months → 300/period; post 2, then settle.
    let (deferral_id, schedule_id) =
        register_deferral(&f, deferral_spec("ACC1", "ACCRUAL", "900.0000", 3)).await;
    for seq in 1..=2 {
        let occ = occurrence_id(&f, schedule_id, seq).await;
        post_occurrence(&f, occ).await.expect("post accrual");
    }
    assert_eq!(posted_total(&f, schedule_id).await, d("600.0000"));

    let approval_id = Uuid::new_v4();
    let spec = SettleSpec {
        deferral_id,
        accounting_date: date("2026-08-15"),
        contra_account: CLEARING.into(),
        approval_id,
        rate_version_id: None,
        reason: "invoice arrived".into(),
        correlation_id: None,
        causation_id: None,
    };
    let payload = service::settle_payload(&spec);
    seed_approval(
        &f,
        approval_id,
        "assets.deferral.settle",
        &env_bound(
            &f,
            "assets.deferral.settle",
            "fa_deferrals",
            spec.deferral_id,
            approval_id,
            payload,
        ),
        &deferral_id.to_string(),
        Some(1),
    )
    .await;
    let exec = service::settle_deferral(&f.harness.registry, &f.owner_ctx, &key("settle"), spec)
        .await
        .expect("settle");
    let settle_journal = match exec {
        Execution::Committed { receipt, .. } => {
            let result = receipt.result.unwrap();
            Uuid::parse_str(result["journals"][0]["journal_id"].as_str().unwrap()).unwrap()
        }
        _ => panic!("settle should commit"),
    };
    // DR accrued liability 600 / CR clearing 600 — the accrued balance is
    // released by a REVERSAL occurrence, and the unposted period is
    // superseded (never postable again).
    let lines = journal_lines(&f, settle_journal).await;
    assert_eq!(
        lines,
        vec![
            (ACCRUED_LIAB.to_string(), d("600.0000"), Decimal::ZERO),
            (CLEARING.to_string(), Decimal::ZERO, d("600.0000")),
        ]
    );
    assert_eq!(
        q1_val(
            &f,
            &format!(
                "SELECT status AS s FROM {} WHERE deferral_id = '{deferral_id}'",
                f.tenant.table("fa_deferrals")
            ),
            "s",
        )
        .await,
        "SETTLED"
    );
    let rev: String = q1_val(
        &f,
        &format!(
            "SELECT status AS s FROM {} WHERE schedule_id = '{schedule_id}' \
             AND kind = 'REVERSAL' AND book_id = '{}'",
            f.tenant.table("fa_schedule_occurrences"),
            f.primary_book
        ),
        "s",
    )
    .await;
    assert_eq!(rev, "POSTED");
    // Posted charges flip REVERSED — the accrual release unwinds them
    // economically (the journals themselves stay immutable; the unwind is
    // carried by the REVERSAL occurrence + settlement journal links). The
    // unposted tail supersedes.
    assert_eq!(
        occ_statuses(&f, schedule_id).await,
        vec![
            ("1".to_string(), "REVERSED".to_string()),
            ("2".to_string(), "REVERSED".to_string()),
            ("3".to_string(), "SUPERSEDED".to_string()),
        ]
    );

    // Prepaid: 800 over 2 months → runs to COMPLETE.
    let (pd, ps) = register_deferral(&f, deferral_spec("PP1", "PREPAID", "800.0000", 2)).await;
    post_due(&f, ps, "2026-10-31").await.expect("prepaid sweep");
    assert_eq!(
        q1_val(
            &f,
            &format!(
                "SELECT status AS s FROM {} WHERE deferral_id = '{pd}'",
                f.tenant.table("fa_deferrals")
            ),
            "s",
        )
        .await,
        "COMPLETE"
    );
    assert_eq!(posted_total(&f, ps).await, d("800.0000"));
}

/// Impairment posts an approved adjustment (DR impairment loss / CR
/// accumulated depreciation) without mutating posted history; a missing
/// approval is denied.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn impairment_posts_approved_adjustment() {
    let Some(f) = fixture("sched_impair").await else {
        return;
    };
    activate_map(&f, "FA_DEPRECIATION", &[f.primary_book]).await;
    activate_map(&f, "FA_ASSET_ACQUISITION", &[f.primary_book]).await;
    activate_map(&f, "FA_IMPAIRMENT", &[f.primary_book]).await;

    let (asset_id, schedule_id) = register_asset(&f, asset_spec("A5", "1200.0000", 3)).await;
    capitalize(&f, asset_id).await;
    let occ1 = occurrence_id(&f, schedule_id, 1).await;
    post_occurrence(&f, occ1).await.expect("post p1");

    // No approval → denied.
    let err = service::impair_asset(
        &f.harness.registry,
        &f.owner_ctx,
        &key("impair"),
        ImpairSpec {
            asset_id,
            amount: "200.0000".into(),
            accounting_date: date("2026-07-15"),
            loss_account: IMPAIR_LOSS.into(),
            approval_id: Uuid::new_v4(),
            rate_version_id: None,
            reason: "damage".into(),
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect_err("impair needs approval");
    assert_eq!(err.code(), "FORBIDDEN");

    let approval_id = Uuid::new_v4();
    let spec = ImpairSpec {
        asset_id,
        amount: "200.0000".into(),
        accounting_date: date("2026-07-15"),
        loss_account: IMPAIR_LOSS.into(),
        approval_id,
        rate_version_id: None,
        reason: "damage".into(),
        correlation_id: None,
        causation_id: None,
    };
    let payload = service::impair_payload(&spec);
    seed_approval(
        &f,
        approval_id,
        "assets.asset.impair",
        &env_bound(
            &f,
            "assets.asset.impair",
            "fa_assets",
            spec.asset_id,
            approval_id,
            payload,
        ),
        &asset_id.to_string(),
        Some(2),
    )
    .await;
    let exec = service::impair_asset(&f.harness.registry, &f.owner_ctx, &key("impair"), spec)
        .await
        .expect("impair");
    let impair_journal = match exec {
        Execution::Committed { receipt, .. } => Uuid::parse_str(
            receipt.result.unwrap()["journals"][0]["journal_id"]
                .as_str()
                .unwrap(),
        )
        .unwrap(),
        _ => panic!("impair should commit"),
    };
    let lines = journal_lines(&f, impair_journal).await;
    assert_eq!(
        lines,
        vec![
            (IMPAIR_LOSS.to_string(), d("200.0000"), Decimal::ZERO),
            (ACC_DEP.to_string(), Decimal::ZERO, d("200.0000")),
        ]
    );

    // Posted history untouched; the next pending period still posts.
    let occ2 = occurrence_id(&f, schedule_id, 2).await;
    post_occurrence(&f, occ2).await.expect("post p2");
    assert_eq!(posted_total(&f, schedule_id).await, d("800.0000"));
    // 4 journals total: acquisition + dep1 + impairment + dep2.
    assert_eq!(journal_count(&f, f.primary_book).await, 4);
}

/// Capability + scope gates: a principal without `journal:post` cannot post
/// occurrences; an occurrence of a foreign entity is denied.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn capability_and_scope_denied() {
    let Some(f) = fixture("sched_denied").await else {
        return;
    };
    activate_map(&f, "FA_DEPRECIATION", &[f.primary_book]).await;
    activate_map(&f, "FA_ASSET_ACQUISITION", &[f.primary_book]).await;
    let (asset_id, schedule_id) = register_asset(&f, asset_spec("A6", "300.0000", 1)).await;
    capitalize(&f, asset_id).await;
    let occ = occurrence_id(&f, schedule_id, 1).await;

    // DATA_ENTRY role has no journal:post capability.
    let clerk = Uuid::new_v4();
    catalog_insert_user(&f.harness, clerk).await;
    catalog_assign(
        &f.harness,
        clerk,
        f.tenant.tenant_id,
        "DATA_ENTRY",
        &scopes_sql(&["ledger:read", "ledger:write"]),
    )
    .await;
    identity::grant_entity_membership(
        &f.harness.registry,
        f.owner_ctx.principal().id(),
        f.entity_id,
        clerk,
        "DATA_ENTRY",
        &["ledger:read".to_string(), "ledger:write".to_string()],
    )
    .await
    .expect("clerk membership");
    let clerk_ctx = authorization::resolve_rest(
        &f.harness.registry,
        &f.tenant.ctx(&clerk.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(f.entity_id),
            book_id: Some(f.primary_book),
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("clerk ctx");
    let err = service::post_occurrence(
        &f.harness.registry,
        &clerk_ctx,
        &key("denied"),
        OccurrencePostSpec {
            occurrence_id: occ,
            rate_version_id: None,
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect_err("capability denied");
    assert_eq!(err.code(), "FORBIDDEN");

    // A foreign tenant's context cannot post this entity's occurrence —
    // the occurrence does not exist in its schema at all (tenant isolation
    // fails closed), and the home row must stay PENDING with no journal.
    let f2 = fixture("sched_scope_f").await.expect("foreign fixture");
    let err = service::post_occurrence(
        &f2.harness.registry,
        &f2.owner_ctx,
        &key("denied-foreign"),
        OccurrencePostSpec {
            occurrence_id: occ,
            rate_version_id: None,
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect_err("foreign tenant denied");
    assert_ne!(err.code(), "");

    // Unbounded method claims are denied, not silently approximated.
    let mut bad = asset_spec("A7", "100.0000", 1);
    bad.method = "DECLINING_BALANCE".into();
    let err = service::register_asset(&f.harness.registry, &f.owner_ctx, &key("bad"), bad)
        .await
        .expect_err("unsupported method denied");
    assert_eq!(err.code(), "FEATURE_UNAVAILABLE");
}
