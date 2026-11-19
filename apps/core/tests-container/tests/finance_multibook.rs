//! E02 real-Postgres proofs for the secondary-books lane (handoff §14.2
//! normative, §25 acceptance):
//!
//! - one business source posts primary + secondary books in ONE command
//!   transaction (`books.batch.post`) — each book's journal balances
//!   independently in its own currency, with a bound FX rate version when
//!   the book's currency differs;
//! - a SECONDARY leg commits a `SECONDARY_BOOK_JOURNAL_ENTRY` event —
//!   recorded truth in `events`, never projected into
//!   `chart_of_accounts.current_balance` / `projected_ledger_entries`
//!   (the legacy read surface stays PRIMARY-only);
//! - `books.adjustment.post` writes a book-only adjustment on a SECONDARY
//!   book without touching the primary;
//! - a leg failure aborts the whole batch — a partial book projection
//!   never survives;
//! - `books.initialize` opens a DRAFT SECONDARY book from a declared
//!   procedure + bound approval — never a copy of primary balances;
//! - cross-entity book writes are denied;
//! - treatment maps are versioned (one ACTIVE per `(entity, source_kind)`)
//!   and every effect links source + map version + rate version.
//!
//! `#[path]`-include of the module's own `mod.rs` — identical bytes to
//! the post-wiring build. The tenant DDL applied is the byte-identical
//! `books::ddl::TENANT_DDL` proposed for the tenant_template migration.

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
mod ledger {
    pub use core_lib::ledger::*;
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
    /// The included books tree sees itself through
    /// `crate::finance::books::*` — map that to the `#[path]`-included
    /// module below, like the post-wiring crate.
    pub mod books {
        #[allow(unused_imports)]
        pub use crate::books::*;
    }
}

#[allow(dead_code)]
#[path = "../../src/finance/books/mod.rs"]
pub mod books;

use std::str::FromStr;

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, Statement};
use uuid::Uuid;

use books::types::*;
use core_lib::finance::authorization;
use core_lib::finance::commands::uow::Execution;
use core_lib::finance::context;
use core_lib::finance::context::AccountingDate;
use core_lib::finance::{fx, identity};
use core_lib::workspaces::OWNER_SCOPES;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};

const POST_DATE: &str = "2026-06-15";
const BANK: &str = "1000";
const AR: &str = "1200";
const REVENUE: &str = "4000";
const EXPENSE: &str = "5000";
const OPENING_EQUITY: &str = "6000";
const IFRS_AR: &str = "9000";
const IFRS_REVENUE: &str = "9100";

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
// fixture — kernel stack + the books DDL under test; one owner principal.
// ---------------------------------------------------------------------------

struct Mb {
    harness: FinanceHarness,
    tenant: TenantFixture,
    entity_id: Uuid,
    primary_book: Uuid,
    owner_ctx: authorization::ResolvedExecutionContext,
}

async fn fixture(label: &str) -> Option<Mb> {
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
    // The E02 bytes-under-test — same file as the proposed migration.
    ht.exec(books::ddl::TENANT_DDL).await.expect("books ddl");

    seed_calendar(&ht.tx, book.id).await;
    ht.exec(
        "INSERT INTO chart_of_accounts \
         (account_number, account_name, account_type, current_balance, is_active) \
         VALUES \
         ('1000','Operating bank','ASSET',0,true), \
         ('1200','Accounts receivable','ASSET',0,true), \
         ('4000','Revenue','REVENUE',0,true), \
         ('5000','Expense','EXPENSE',0,true), \
         ('6000','Opening equity','EQUITY',0,true), \
         ('9000','IFRS receivable','ASSET',0,true), \
         ('9100','IFRS revenue','REVENUE',0,true)",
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
            correlation_id: Some("corr-e02".into()),
            causation_id: None,
        },
    )
    .await
    .expect("owner ctx");

    Some(Mb {
        harness,
        tenant,
        entity_id: mapped.entity_id,
        primary_book: book.id,
        owner_ctx,
    })
}

/// Fiscal year + June/July 2026 periods on a book (calendar DDL is the
/// context kernel's — no lifecycle gate, periods are creatable on DRAFT
/// books).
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
        (6, "2026-06", "2026-06-01", "2026-07-01"),
        (7, "2026-07", "2026-07-01", "2026-08-01"),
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
             VALUES ('{user}','{user}@mb.test','!external-auth','','') \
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

async fn create_secondary(f: &Mb, code: &str, currency: &str) -> Uuid {
    let exec = books::service::create_secondary_book(
        &f.harness.registry,
        &f.owner_ctx,
        &key(&format!("create-secondary-{code}")),
        SecondaryBookSpec {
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

/// The declared-init approval — direct fixture row, `APPROVED`, bound to
/// the exact payload digest and the book's version.
async fn insert_approval(f: &Mb, spec: &InitializeSpec, bound_digest: &str, book_version: i64) {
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
        spec.approval_id,
        f.entity_id,
        f.primary_book,
        spec.book_id,
        book_version,
        f.owner_ctx.principal().id(),
    ))
    .await
    .expect("approval seed");
}

/// Initialize a DRAFT secondary under the declared procedure: builds the
/// payload, seeds a bound APPROVED approval, runs the command.
async fn initialize(f: &Mb, book_id: Uuid, opening: Vec<SourceLine>) -> Execution {
    let approval_id = Uuid::new_v4();
    let spec = InitializeSpec {
        book_id,
        procedure: "DECLARED_OPENING".into(),
        procedure_version: "1".into(),
        source_ref: "manifest://reviewed-tb-2026-06".into(),
        opening_date: date(POST_DATE),
        opening_lines: opening,
        approval_id,
        correlation_id: None,
        causation_id: None,
    };
    let payload = books::init::initialize_payload(&spec);
    let bound_digest = books::init::initialize_bound_digest(&payload);
    insert_approval(f, &spec, &bound_digest, 1).await;
    books::service::initialize_book(&f.harness.registry, &f.owner_ctx, &key("init"), spec)
        .await
        .expect("initialize")
}

/// An initialized SECONDARY book (no opening balances — the declaration
/// itself is the evidence).
async fn initialized_secondary(f: &Mb, code: &str, currency: &str) -> Uuid {
    let book_id = create_secondary(f, code, currency).await;
    {
        let ht = f.harness.begin_tx(&f.tenant).await;
        seed_calendar(&ht.tx, book_id).await;
        ht.commit().await.expect("secondary calendar");
    }
    let exec = initialize(f, book_id, vec![]).await;
    match exec {
        Execution::Committed { .. } => book_id,
        _ => panic!("initialize should commit"),
    }
}

/// Create + activate a map over the given `(book_id, treatment, [map])`
/// rules.
async fn activate_map(
    f: &Mb,
    source_kind: &str,
    version: i32,
    rules: Vec<TreatmentRuleSpec>,
) -> Uuid {
    let created = books::service::create_treatment_map(
        &f.harness.registry,
        &f.owner_ctx,
        &key("map-create"),
        TreatmentMapSpec {
            source_kind: source_kind.into(),
            version,
            name: format!("{source_kind} v{version}"),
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
        MapActivateSpec {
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

fn rule(
    book_id: Uuid,
    ordinal: i32,
    treatment: &str,
    account_map: &[(&str, &str)],
) -> TreatmentRuleSpec {
    TreatmentRuleSpec {
        book_id,
        ordinal,
        treatment: treatment.into(),
        account_map: account_map
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect(),
    }
}

fn src_line(account: &str, debit: &str, credit: &str) -> SourceLine {
    SourceLine {
        account_number: account.into(),
        debit: debit.into(),
        credit: credit.into(),
        dimension_set_id: None,
    }
}

fn batch_spec(source_id: &str, lines: Vec<SourceLine>) -> BatchSpec {
    BatchSpec {
        source_kind: "MANUAL_JOURNAL".into(),
        source_id: source_id.into(),
        accounting_date: date(POST_DATE),
        description: format!("journal for {source_id}"),
        source_currency: "USD".into(),
        source_lines: lines,
        treatment_map_id: None,
        rate_version_id: None,
        adjustment_lines: Default::default(),
        correlation_id: None,
        causation_id: None,
    }
}

async fn post_batch(f: &Mb, spec: BatchSpec) -> Result<Execution, books::BooksError> {
    books::service::post_batch(&f.harness.registry, &f.owner_ctx, &key("batch"), spec).await
}

async fn post_adjustment(
    f: &Mb,
    book_id: Uuid,
    lines: Vec<SourceLine>,
) -> Result<Execution, books::BooksError> {
    books::service::post_adjustment(
        &f.harness.registry,
        &f.owner_ctx,
        &key("adjust"),
        AdjustmentSpec {
            book_id,
            accounting_date: date(POST_DATE),
            description: "secondary-only adjustment".into(),
            lines,
            source_kind: None,
            source_id: None,
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
}

/// Publish one USD→EUR rate version; returns its `rate_version_id`.
async fn publish_usd_eur(f: &Mb, rate: &str) -> Uuid {
    let exec = fx::service::publish_rates(
        &f.harness.registry,
        &f.owner_ctx,
        &key("feed"),
        fx::types::RatePublishSpec {
            source_name: "ecb".into(),
            version_label: "usd-eur-fixture".into(),
            effective_date: date("2026-06-01"),
            lines: vec![fx::types::RateLine {
                base_currency: "USD".into(),
                quote_currency: "EUR".into(),
                rate: Decimal::from_str(rate).unwrap(),
                value_date: date("2026-06-01"),
            }],
            note: None,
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

// ---- SQL probes -----------------------------------------------------------

async fn q1(f: &Mb, sql: &str) -> Option<sea_orm::QueryResult> {
    let pool = f.harness.pool_conn().await;
    pool.query_one(Statement::from_string(
        sea_orm::DbBackend::Postgres,
        sql.to_string(),
    ))
    .await
    .expect("q1")
}

async fn journal_count(f: &Mb, book_id: Uuid) -> i64 {
    q1(
        f,
        &format!(
            "SELECT count(*)::text AS n FROM {} WHERE book_id = '{book_id}'",
            f.tenant.table("book_journals")
        ),
    )
    .await
    .and_then(|r| r.try_get::<String>("", "n").ok())
    .map(|s| s.parse().unwrap())
    .unwrap()
}

async fn event_count(f: &Mb, event_type: &str) -> i64 {
    q1(
        f,
        &format!(
            "SELECT count(*)::text AS n FROM {} WHERE event_type = '{event_type}'",
            f.tenant.table("events")
        ),
    )
    .await
    .and_then(|r| r.try_get::<String>("", "n").ok())
    .map(|s| s.parse().unwrap())
    .unwrap()
}

async fn book_balance(f: &Mb, book_id: Uuid) -> (Decimal, Decimal) {
    let row = q1(
        f,
        &format!(
            "SELECT COALESCE(sum(functional_debit::numeric),0)::text AS d, \
             COALESCE(sum(functional_credit::numeric),0)::text AS c \
             FROM {} WHERE book_id = '{book_id}'",
            f.tenant.table("book_journal_lines")
        ),
    )
    .await
    .expect("balance row");
    let d = Decimal::from_str(&row.try_get::<String>("", "d").unwrap()).unwrap();
    let c = Decimal::from_str(&row.try_get::<String>("", "c").unwrap()).unwrap();
    (d, c)
}

async fn chart_balance(f: &Mb, account: &str) -> Decimal {
    q1(
        f,
        &format!(
            "SELECT current_balance::text AS b FROM {} WHERE account_number = '{account}'",
            f.tenant.table("chart_of_accounts")
        ),
    )
    .await
    .and_then(|r| r.try_get::<String>("", "b").ok())
    .map(|s| Decimal::from_str(&s).unwrap())
    .unwrap_or(Decimal::ZERO)
}

async fn projected_count(f: &Mb) -> i64 {
    q1(
        f,
        &format!(
            "SELECT count(*)::text AS n FROM {}",
            f.tenant.table("projected_ledger_entries")
        ),
    )
    .await
    .and_then(|r| r.try_get::<String>("", "n").ok())
    .map(|s| s.parse().unwrap())
    .unwrap()
}

async fn effect_sources(f: &Mb, source_id: &str) -> Vec<(String, String, String)> {
    let pool = f.harness.pool_conn().await;
    let rows = pool
        .query_all(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT book_id::text AS b, treatment_map_id::text AS m, \
                 treatment_map_version::text AS v FROM {} WHERE source_id = '{source_id}' \
                 ORDER BY book_id",
                f.tenant.table("book_effect_sources")
            ),
        ))
        .await
        .expect("effect sources");
    rows.iter()
        .map(|r| {
            (
                r.try_get::<String>("", "b").unwrap(),
                r.try_get::<String>("", "m").unwrap_or_default(),
                r.try_get::<String>("", "v").unwrap_or_default(),
            )
        })
        .collect()
}

async fn book_lifecycle(f: &Mb, book_id: Uuid) -> String {
    q1(
        f,
        &format!(
            "SELECT lifecycle AS l FROM {} WHERE id = '{book_id}'",
            f.tenant.table("books")
        ),
    )
    .await
    .and_then(|r| r.try_get::<String>("", "l").ok())
    .unwrap()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

/// §14.2 + §25: one source posts primary + two secondaries in ONE command
/// transaction — each book balanced independently, each journal linked to
/// source + map version (+ bound rate for the FX-converted leg).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn batch_posts_all_books_atomically() {
    let Some(f) = fixture("mb_batch").await else {
        return;
    };
    let eur = initialized_secondary(&f, "IFRS", "EUR").await;
    let usd = initialized_secondary(&f, "MGMT", "USD").await;
    publish_usd_eur(&f, "0.9000").await;
    let map_id = activate_map(
        &f,
        "MANUAL_JOURNAL",
        1,
        vec![
            rule(f.primary_book, 1, "MIRROR", &[]),
            rule(eur, 2, "MIRROR", &[]),
            rule(usd, 3, "REMAP", &[(AR, IFRS_AR), (REVENUE, IFRS_REVENUE)]),
        ],
    )
    .await;

    let source_id = format!("INV-{}", Uuid::new_v4());
    let exec = post_batch(
        &f,
        batch_spec(
            &source_id,
            vec![
                src_line(AR, "100.0000", "0"),
                src_line(REVENUE, "0", "100.0000"),
            ],
        ),
    )
    .await
    .expect("batch");
    let journals = match &exec {
        Execution::Committed { receipt, .. } => receipt.result.as_ref().expect("batch result")
            ["journals"]
            .as_array()
            .expect("journals array")
            .len(),
        _ => panic!("batch should commit"),
    };
    assert_eq!(journals, 3, "one journal per mapped book");

    for book in [f.primary_book, eur, usd] {
        assert_eq!(journal_count(&f, book).await, 1);
        let (deb, cred) = book_balance(&f, book).await;
        assert_eq!(deb, cred, "book {book} balances independently");
    }
    // Primary + USD book: identity legs at source amounts; the EUR leg
    // converted at the bound 0.9000.
    assert_eq!(book_balance(&f, f.primary_book).await.0, d("100.0000"));
    assert_eq!(book_balance(&f, eur).await.0, d("90.0000"));
    assert_eq!(book_balance(&f, usd).await.0, d("100.0000"));

    // The REMAP leg hit the mapped accounts, not the source accounts.
    let remapped = q1(
        &f,
        &format!(
            "SELECT count(*)::text AS n FROM {} \
             WHERE book_id = '{usd}' AND account_number IN ('{IFRS_AR}','{IFRS_REVENUE}')",
            f.tenant.table("book_journal_lines")
        ),
    )
    .await
    .and_then(|r| r.try_get::<String>("", "n").ok())
    .map(|s| s.parse::<i64>().unwrap())
    .unwrap();
    assert_eq!(remapped, 2, "REMAP posted to the mapped accounts");

    // Provenance — every effect links source + map + version (+ rate on
    // the converted leg).
    let links = effect_sources(&f, &source_id).await;
    assert_eq!(links.len(), 3);
    for (_, m, v) in &links {
        assert_eq!(*m, map_id.to_string());
        assert_eq!(*v, "1");
    }
    let rate_link = q1(
        &f,
        &format!(
            "SELECT rate_version_id::text AS r, rate_id::text AS ri FROM {} \
             WHERE source_id = '{source_id}' AND book_id = '{eur}'",
            f.tenant.table("book_effect_sources")
        ),
    )
    .await
    .unwrap();
    assert!(rate_link
        .try_get::<Option<String>>("", "r")
        .unwrap()
        .is_some());
    assert!(rate_link
        .try_get::<Option<String>>("", "ri")
        .unwrap()
        .is_some());
}

/// Secondary journals never pollute the legacy read surface: the chart's
/// balances and `projected_ledger_entries` carry ONLY the primary leg —
/// secondary events are recorded under `SECONDARY_BOOK_JOURNAL_ENTRY`
/// (truth, unprojected).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn secondary_journals_never_pollute_legacy() {
    let Some(f) = fixture("mb_legacy").await else {
        return;
    };
    let usd = initialized_secondary(&f, "MGMT", "USD").await;
    activate_map(
        &f,
        "MANUAL_JOURNAL",
        1,
        vec![
            rule(f.primary_book, 1, "MIRROR", &[]),
            rule(usd, 2, "MIRROR", &[]),
        ],
    )
    .await;

    post_batch(
        &f,
        batch_spec(
            "SRC-LEGACY",
            vec![
                src_line(BANK, "500.0000", "0"),
                src_line(REVENUE, "0", "500.0000"),
            ],
        ),
    )
    .await
    .expect("batch");

    // HC03: kernel-posted journals (primary leg included) never touch the
    // legacy projection surface — zero projected lines, zero chart-cache
    // deltas; the book layer is the only truth these writes produce.
    assert_eq!(projected_count(&f).await, 0);
    assert_eq!(chart_balance(&f, BANK).await, Decimal::ZERO);
    assert_eq!(chart_balance(&f, REVENUE).await, Decimal::ZERO);
    // Two journals in the book layer (primary + secondary), two event
    // types as designed.
    assert_eq!(journal_count(&f, f.primary_book).await, 1);
    assert_eq!(journal_count(&f, usd).await, 1);
    assert_eq!(event_count(&f, "BOOK_JOURNAL_ENTRY").await, 1);
    assert_eq!(event_count(&f, "SECONDARY_BOOK_JOURNAL_ENTRY").await, 1);
}

/// `books.adjustment.post` writes only into the named SECONDARY book —
/// the primary's journal head, the chart balances and the projected
/// entries are untouched.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn secondary_only_adjustment_is_isolated() {
    let Some(f) = fixture("mb_adjust").await else {
        return;
    };
    let usd = initialized_secondary(&f, "MGMT", "USD").await;
    activate_map(
        &f,
        "MANUAL_JOURNAL",
        1,
        vec![
            rule(f.primary_book, 1, "MIRROR", &[]),
            rule(usd, 2, "MIRROR", &[]),
        ],
    )
    .await;
    post_batch(
        &f,
        batch_spec(
            "SRC-BASE",
            vec![
                src_line(BANK, "50.0000", "0"),
                src_line(REVENUE, "0", "50.0000"),
            ],
        ),
    )
    .await
    .expect("base batch");

    post_adjustment(
        &f,
        usd,
        vec![
            src_line(EXPENSE, "7.5000", "0"),
            src_line(BANK, "0", "7.5000"),
        ],
    )
    .await
    .expect("adjustment");

    assert_eq!(journal_count(&f, usd).await, 2, "batch + adjustment");
    assert_eq!(
        journal_count(&f, f.primary_book).await,
        1,
        "primary untouched"
    );
    assert_eq!(chart_balance(&f, EXPENSE).await, Decimal::ZERO);
    // HC03: canonical kernel writes never mirror into the legacy surface.
    assert_eq!(projected_count(&f).await, 0);
    let (deb, cred) = book_balance(&f, usd).await;
    assert_eq!(deb, cred);
    assert_eq!(deb, d("57.5000"));
}

/// A leg failure aborts the entire batch — no journal, event, or
/// provenance row survives on ANY book (the multi-book command is one
/// transaction).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn batch_failure_rolls_back_everything() {
    let Some(f) = fixture("mb_atomic").await else {
        return;
    };
    let usd = initialized_secondary(&f, "MGMT", "USD").await;
    activate_map(
        &f,
        "MANUAL_JOURNAL",
        1,
        vec![
            rule(f.primary_book, 1, "MIRROR", &[]),
            rule(usd, 2, "MIRROR", &[]),
        ],
    )
    .await;

    // Close the secondary's covering period — its leg cannot post.
    {
        let pool = f.harness.pool_conn().await;
        pool.execute_unprepared(&format!(
            "UPDATE {} SET state = 'CLOSED' WHERE book_id = '{usd}' \
             AND start_date <= DATE '2026-06-15' AND end_date > DATE '2026-06-15'",
            f.tenant.table("fiscal_periods")
        ))
        .await
        .expect("close period");
    }

    let result = post_batch(
        &f,
        batch_spec(
            "SRC-ROLLBACK",
            vec![
                src_line(BANK, "25.0000", "0"),
                src_line(REVENUE, "0", "25.0000"),
            ],
        ),
    )
    .await;
    let err = result.expect_err("batch must fail");
    assert_eq!(err.code(), "PERIOD_CLOSED");

    // Nothing survived — on either book.
    assert_eq!(journal_count(&f, f.primary_book).await, 0);
    assert_eq!(journal_count(&f, usd).await, 0);
    assert_eq!(event_count(&f, "BOOK_JOURNAL_ENTRY").await, 0);
    assert_eq!(event_count(&f, "SECONDARY_BOOK_JOURNAL_ENTRY").await, 0);
    assert_eq!(chart_balance(&f, BANK).await, Decimal::ZERO);
    assert!(effect_sources(&f, "SRC-ROLLBACK").await.is_empty());
}

/// The opening journal comes from a DECLARED procedure bound to an
/// approval — never a copy of current primary balances.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn initialize_uses_declared_opening() {
    let Some(f) = fixture("mb_init").await else {
        return;
    };
    let book = create_secondary(&f, "IFRS", "EUR").await;
    assert_eq!(book_lifecycle(&f, book).await, "DRAFT");
    {
        let ht = f.harness.begin_tx(&f.tenant).await;
        seed_calendar(&ht.tx, book).await;
        ht.commit().await.expect("calendar");
    }

    let exec = initialize(
        &f,
        book,
        vec![
            src_line(BANK, "90.0000", "0"),
            src_line(OPENING_EQUITY, "0", "90.0000"),
        ],
    )
    .await;
    match exec {
        Execution::Committed { receipt, .. } => {
            let result = receipt.result.expect("init result");
            assert_eq!(result["lifecycle"].as_str().unwrap(), "ACTIVE");
        }
        _ => panic!("initialize should commit"),
    }

    assert_eq!(book_lifecycle(&f, book).await, "ACTIVE");
    assert_eq!(
        journal_count(&f, book).await,
        1,
        "the declared opening journal"
    );
    let (deb, cred) = book_balance(&f, book).await;
    assert_eq!(deb, d("90.0000"));
    assert_eq!(deb, cred);

    // The initialization evidence row binds the procedure + approval +
    // opening journal — and no copy of primary balances happened (primary
    // has no journals at all here).
    let row = q1(
        &f,
        &format!(
            "SELECT procedure, procedure_version, approval_id::text AS a, \
             journal_id::text AS j, manifest_digest FROM {} WHERE book_id = '{book}'",
            f.tenant.table("book_initializations")
        ),
    )
    .await
    .expect("init row");
    assert_eq!(
        row.try_get::<String>("", "procedure").unwrap(),
        "DECLARED_OPENING"
    );
    assert!(row.try_get::<Option<String>>("", "j").unwrap().is_some());
    assert_eq!(journal_count(&f, f.primary_book).await, 0);
}

/// `books.initialize` fails closed without a usable binding: a REQUESTED
/// (undecided) approval never activates the book; a foreign approval id is
/// rejected.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn initialize_denied_without_bound_approval() {
    let Some(f) = fixture("mb_init_denied").await else {
        return;
    };
    let book = create_secondary(&f, "IFRS", "EUR").await;
    {
        let ht = f.harness.begin_tx(&f.tenant).await;
        seed_calendar(&ht.tx, book).await;
        ht.commit().await.expect("calendar");
    }

    // No such approval at all.
    let spec = InitializeSpec {
        book_id: book,
        procedure: "DECLARED_OPENING".into(),
        procedure_version: "1".into(),
        source_ref: "manifest://tb".into(),
        opening_date: date(POST_DATE),
        opening_lines: vec![],
        approval_id: Uuid::new_v4(),
        correlation_id: None,
        causation_id: None,
    };
    let err =
        books::service::initialize_book(&f.harness.registry, &f.owner_ctx, &key("init"), spec)
            .await
            .expect_err("missing approval must fail");
    assert_eq!(err.code(), "FORBIDDEN");

    // A REQUESTED (undecided) approval bound to this intent still denies.
    let approval_id = Uuid::new_v4();
    let spec = InitializeSpec {
        approval_id,
        book_id: book,
        procedure: "DECLARED_OPENING".into(),
        procedure_version: "1".into(),
        source_ref: "manifest://tb".into(),
        opening_date: date(POST_DATE),
        opening_lines: vec![],
        correlation_id: None,
        causation_id: None,
    };
    let digest = books::init::initialize_bound_digest(&books::init::initialize_payload(&spec));
    {
        let pool = f.harness.pool_conn().await;
        pool.execute_unprepared(&format!(
            "INSERT INTO {} \
             (approval_id, entity_id, book_id, operation, contract_version, \
             bound_digest, approver_spec, expires_at, requester, state) \
             VALUES ('{approval_id}','{}','{}','books.initialize',1,'{digest}',\
             '{{}}'::jsonb,NOW() + interval '1 day','{{\"kind\":\"USER\"}}'::jsonb,'REQUESTED')",
            f.tenant.table("approvals"),
            f.entity_id,
            f.primary_book,
        ))
        .await
        .expect("requested approval");
    }
    let err =
        books::service::initialize_book(&f.harness.registry, &f.owner_ctx, &key("init"), spec)
            .await
            .expect_err("pending approval must fail");
    assert_eq!(err.code(), "APPROVAL_REQUIRED");
    assert!(err.reason().contains("approval_pending"));
    assert_eq!(book_lifecycle(&f, book).await, "DRAFT");
}

/// A SECONDARY book that was never initialized cannot take a batch leg —
/// and a batch on an unactivated map fails closed too.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn draft_book_and_draft_map_are_denied() {
    let Some(f) = fixture("mb_draft").await else {
        return;
    };
    let draft = create_secondary(&f, "IFRS", "USD").await;

    // Map created but never activated.
    let created = books::service::create_treatment_map(
        &f.harness.registry,
        &f.owner_ctx,
        &key("map"),
        TreatmentMapSpec {
            source_kind: "MANUAL_JOURNAL".into(),
            version: 1,
            name: "draft".into(),
            description: "".into(),
            rules: vec![
                rule(f.primary_book, 1, "MIRROR", &[]),
                rule(draft, 2, "MIRROR", &[]),
            ],
        },
    )
    .await
    .expect("create map");
    let map_id = match created {
        Execution::Committed { receipt, .. } => Uuid::parse_str(
            receipt.result.unwrap()["treatment_map_id"]
                .as_str()
                .unwrap(),
        )
        .unwrap(),
        _ => panic!("create"),
    };
    let mut spec = batch_spec(
        "SRC-DRAFT",
        vec![
            src_line(BANK, "10.0000", "0"),
            src_line(REVENUE, "0", "10.0000"),
        ],
    );
    let err = post_batch(&f, spec.clone())
        .await
        .expect_err("no active map");
    assert_eq!(err.code(), "FORBIDDEN");
    assert!(err.reason().contains("no_active_treatment_map"));

    // Pinning the DRAFT map explicitly fails the same way.
    spec.treatment_map_id = Some(map_id);
    let err = post_batch(&f, spec).await.expect_err("draft map pinned");
    assert_eq!(err.code(), "FORBIDDEN");

    // Activate the map — now the DRAFT book's leg is what fails.
    books::service::activate_treatment_map(
        &f.harness.registry,
        &f.owner_ctx,
        &key("map-act"),
        MapActivateSpec {
            treatment_map_id: map_id,
        },
    )
    .await
    .expect("activate");
    let err = post_batch(
        &f,
        batch_spec(
            "SRC-DRAFT2",
            vec![
                src_line(BANK, "10.0000", "0"),
                src_line(REVENUE, "0", "10.0000"),
            ],
        ),
    )
    .await
    .expect_err("draft book leg");
    assert_eq!(err.code(), "FORBIDDEN");
    assert!(err.reason().contains("book_not_active"));
}

/// Replay: the same idempotency key returns the recorded receipt — no
/// second journals on any book.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn replay_binds_the_same_rows() {
    let Some(f) = fixture("mb_replay").await else {
        return;
    };
    let usd = initialized_secondary(&f, "MGMT", "USD").await;
    activate_map(
        &f,
        "MANUAL_JOURNAL",
        1,
        vec![
            rule(f.primary_book, 1, "MIRROR", &[]),
            rule(usd, 2, "MIRROR", &[]),
        ],
    )
    .await;

    let spec = batch_spec(
        "SRC-REPLAY",
        vec![
            src_line(BANK, "40.0000", "0"),
            src_line(REVENUE, "0", "40.0000"),
        ],
    );
    let first = books::service::post_batch(
        &f.harness.registry,
        &f.owner_ctx,
        "replay-key-1",
        spec.clone(),
    )
    .await
    .expect("first batch");
    let command_id_1 = match first {
        Execution::Committed { receipt, .. } => receipt.command_id,
        _ => panic!("first should commit"),
    };
    let second =
        books::service::post_batch(&f.harness.registry, &f.owner_ctx, "replay-key-1", spec)
            .await
            .expect("replay");
    match second {
        Execution::Replay { receipt, .. } => {
            assert_eq!(receipt.command_id, command_id_1);
        }
        Execution::Committed { .. } => panic!("replay must not re-execute"),
    }
    assert_eq!(journal_count(&f, f.primary_book).await, 1);
    assert_eq!(journal_count(&f, usd).await, 1);
    assert_eq!(event_count(&f, "SECONDARY_BOOK_JOURNAL_ENTRY").await, 1);
}

/// Activating v2 of a map retires v1 in the same transaction; later
/// batches bind the v2 id+version on their provenance rows.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn map_activation_supersedes_prior_version() {
    let Some(f) = fixture("mb_versions").await else {
        return;
    };
    let usd = initialized_secondary(&f, "MGMT", "USD").await;
    let v1 = activate_map(
        &f,
        "MANUAL_JOURNAL",
        1,
        vec![
            rule(f.primary_book, 1, "MIRROR", &[]),
            rule(usd, 2, "MIRROR", &[]),
        ],
    )
    .await;
    let v2 = activate_map(
        &f,
        "MANUAL_JOURNAL",
        2,
        vec![
            rule(f.primary_book, 1, "MIRROR", &[]),
            rule(usd, 2, "REMAP", &[(REVENUE, IFRS_REVENUE)]),
        ],
    )
    .await;

    let status = q1(
        &f,
        &format!(
            "SELECT status AS s FROM {} WHERE treatment_map_id = '{v1}'",
            f.tenant.table("book_treatment_maps")
        ),
    )
    .await
    .and_then(|r| r.try_get::<String>("", "s").ok())
    .unwrap();
    assert_eq!(status, "RETIRED");

    let source_id = "SRC-V2";
    post_batch(
        &f,
        batch_spec(
            source_id,
            vec![
                src_line(BANK, "30.0000", "0"),
                src_line(REVENUE, "0", "30.0000"),
            ],
        ),
    )
    .await
    .expect("v2 batch");
    for (_, m, v) in effect_sources(&f, source_id).await {
        assert_eq!(m, v2.to_string());
        assert_eq!(v, "2");
    }
}

/// A converted leg requires a bound rate — absent one the batch fails
/// `RATE_REQUIRED` and writes nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn conversion_without_rate_is_denied() {
    let Some(f) = fixture("mb_rate").await else {
        return;
    };
    let eur = initialized_secondary(&f, "IFRS", "EUR").await;
    activate_map(
        &f,
        "MANUAL_JOURNAL",
        1,
        vec![
            rule(f.primary_book, 1, "MIRROR", &[]),
            rule(eur, 2, "MIRROR", &[]),
        ],
    )
    .await;
    // No rate published for USD→EUR.
    let err = post_batch(
        &f,
        batch_spec(
            "SRC-NORATE",
            vec![
                src_line(BANK, "10.0000", "0"),
                src_line(REVENUE, "0", "10.0000"),
            ],
        ),
    )
    .await
    .expect_err("rate required");
    assert_eq!(err.code(), "RATE_REQUIRED");
    assert_eq!(journal_count(&f, f.primary_book).await, 0);
    assert_eq!(journal_count(&f, eur).await, 0);
}

/// An `ADJUST` rule builds its leg from the request's book-only lines
/// (already in the book's currency) instead of projecting the source lines.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn adjust_leg_uses_book_lines() {
    let Some(f) = fixture("mb_adjust_leg").await else {
        return;
    };
    let usd = initialized_secondary(&f, "MGMT", "USD").await;
    activate_map(
        &f,
        "MANUAL_JOURNAL",
        1,
        vec![
            rule(f.primary_book, 1, "MIRROR", &[]),
            rule(usd, 2, "ADJUST", &[]),
        ],
    )
    .await;

    let mut spec = batch_spec(
        "SRC-ADJ",
        vec![
            src_line(BANK, "80.0000", "0"),
            src_line(REVENUE, "0", "80.0000"),
        ],
    );
    spec.adjustment_lines.insert(
        usd,
        vec![
            src_line(EXPENSE, "3.2500", "0"),
            src_line(BANK, "0", "3.2500"),
        ],
    );
    post_batch(&f, spec).await.expect("adjust batch");

    assert_eq!(journal_count(&f, f.primary_book).await, 1);
    assert_eq!(journal_count(&f, usd).await, 1);
    // The ADJUST book carries only its own lines — no source-line echo.
    let (deb, cred) = book_balance(&f, usd).await;
    assert_eq!(deb, d("3.2500"));
    assert_eq!(deb, cred);
    assert_eq!(chart_balance(&f, EXPENSE).await, Decimal::ZERO);
}

/// Cross-entity book writes are denied — a map rule may never target a
/// book of another entity, and an adjustment on a foreign book is
/// rejected.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cross_entity_book_writes_are_denied() {
    let Some(f) = fixture("mb_cross").await else {
        return;
    };
    // A second entity + an ACTIVE PRIMARY book inside the SAME tenant.
    let foreign_entity = Uuid::new_v4();
    let foreign_book = Uuid::new_v4();
    {
        let ht = f.harness.begin_tx(&f.tenant).await;
        context::create_entity_profile(
            &ht.tx,
            &context::NewEntityProfile {
                entity_id: foreign_entity,
                display_name: "Foreign entity".into(),
                legal_name: "Foreign entity Ltd".into(),
                functional_currency: Some(context::CurrencyCode::parse("USD").unwrap()),
                accounting_timezone: None,
                profile_kind: None,
                profile_version: None,
                country_pack_version: None,
                migration_state: None,
            },
        )
        .await
        .expect("foreign entity");
        ht.tx
            .execute_unprepared(&format!(
                "INSERT INTO {} (id, entity_id, code, name, kind, lifecycle, version) \
                 VALUES ('{foreign_book}','{foreign_entity}','GL','Foreign GL','PRIMARY','ACTIVE',1)",
                f.tenant.table("books")
            ))
            .await
            .expect("foreign book");
        ht.commit().await.expect("foreign fixtures");
    }

    // Map rule pointing at the foreign book.
    let err = books::service::create_treatment_map(
        &f.harness.registry,
        &f.owner_ctx,
        &key("map"),
        TreatmentMapSpec {
            source_kind: "MANUAL_JOURNAL".into(),
            version: 1,
            name: "foreign".into(),
            description: "".into(),
            rules: vec![
                rule(f.primary_book, 1, "MIRROR", &[]),
                rule(foreign_book, 2, "MIRROR", &[]),
            ],
        },
    )
    .await
    .expect_err("foreign rule denied");
    assert_eq!(err.code(), "FORBIDDEN");
    assert!(err.reason().contains("rule_book_scope"));

    // Adjustment into the foreign book.
    let err = post_adjustment(
        &f,
        foreign_book,
        vec![
            src_line(BANK, "1.0000", "0"),
            src_line(OPENING_EQUITY, "0", "1.0000"),
        ],
    )
    .await
    .expect_err("foreign adjustment denied");
    assert_eq!(err.code(), "FORBIDDEN");
}

/// Adjustment gates: only ACTIVE SECONDARY books accept adjustments —
/// DRAFT books and the PRIMARY book are refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn adjustment_gate_requires_active_secondary() {
    let Some(f) = fixture("mb_adj_gate").await else {
        return;
    };
    let draft = create_secondary(&f, "DRAFTY", "USD").await;
    let lines = vec![
        src_line(EXPENSE, "1.0000", "0"),
        src_line(OPENING_EQUITY, "0", "1.0000"),
    ];
    let err = post_adjustment(&f, draft, lines.clone())
        .await
        .expect_err("draft denied");
    assert_eq!(err.code(), "FORBIDDEN");
    assert!(err.reason().contains("book_not_active"));

    let err = post_adjustment(&f, f.primary_book, lines)
        .await
        .expect_err("primary denied");
    assert_eq!(err.code(), "FORBIDDEN");
    assert!(err.reason().contains("adjustment_primary_book"));
}

/// Phase 3c, secondary legs: `journal.reverse` writes the primary book only,
/// and the books lane's secondary legs are separate journals that no ledger
/// event of the reversal reaches. So a primary journal posted together with
/// secondary-book journals is refused (nothing written in any book), while a
/// plain `journal.post` in the same workspace reverses and leaves every
/// secondary book alone.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_journal_with_secondary_legs_is_refused_and_a_plain_one_reverses() {
    use core_lib::finance::posting::{
        post_journal, reverse_journal, JournalPosting, PostingLine, ReverseJournal,
    };
    let Some(f) = fixture("mb_reverse").await else {
        return;
    };
    let eur = initialized_secondary(&f, "IFRS", "EUR").await;
    publish_usd_eur(&f, "0.9000").await;
    activate_map(
        &f,
        "MANUAL_JOURNAL",
        1,
        vec![
            rule(f.primary_book, 1, "MIRROR", &[]),
            rule(eur, 2, "MIRROR", &[]),
        ],
    )
    .await;
    post_batch(
        &f,
        batch_spec(
            &format!("INV-{}", Uuid::new_v4()),
            vec![
                src_line(AR, "100.0000", "0"),
                src_line(REVENUE, "0", "100.0000"),
            ],
        ),
    )
    .await
    .expect("batch posts a journal in each book");
    assert_eq!(journal_count(&f, f.primary_book).await, 1);
    assert_eq!(journal_count(&f, eur).await, 1);

    let primary_journal = q1(
        &f,
        &format!(
            "SELECT id::text AS id FROM {} WHERE book_id = '{}'",
            f.tenant.table("book_journals"),
            f.primary_book
        ),
    )
    .await
    .and_then(|r| r.try_get::<String>("", "id").ok())
    .map(|s| Uuid::parse_str(&s).unwrap())
    .expect("the primary leg");
    let reverse = |journal_id: Uuid, label: &str| {
        let registry = &f.harness.registry;
        let ctx = &f.owner_ctx;
        let key = key(label);
        async move {
            reverse_journal(
                registry,
                ctx,
                ReverseJournal {
                    idempotency_key: key,
                    journal_id,
                    accounting_date: None,
                    description: None,
                    correlation_id: None,
                    causation_id: None,
                },
            )
            .await
        }
    };
    let events_before = event_count(&f, "BOOK_JOURNAL_ENTRY").await;
    let err = reverse(primary_journal, "rev-batch")
        .await
        .expect_err("a journal with secondary legs is not reversed alone");
    assert_eq!(err.code(), "FORBIDDEN", "{err:?}");
    assert!(
        err.reason().contains("journal_has_secondary_legs"),
        "{err:?}"
    );
    assert_eq!(journal_count(&f, f.primary_book).await, 1);
    assert_eq!(journal_count(&f, eur).await, 1);
    assert_eq!(event_count(&f, "BOOK_JOURNAL_ENTRY").await, events_before);

    // A plain posting in the same workspace reverses; the secondary book is
    // untouched and still balances.
    let mut input = JournalPosting {
        idempotency_key: key("plain-post"),
        book_id: Some(f.primary_book),
        accounting_date: date(POST_DATE),
        description: "plain journal".into(),
        lines: vec![
            PostingLine {
                account_number: BANK.into(),
                debit: "40.0000".into(),
                credit: "0.0000".into(),
                currency: None,
                dimension_set_id: None,
                tax: None,
            },
            PostingLine {
                account_number: REVENUE.into(),
                debit: "0.0000".into(),
                credit: "40.0000".into(),
                currency: None,
                dimension_set_id: None,
                tax: None,
            },
        ],
        source_refs: vec![],
        correlation_id: None,
        causation_id: None,
        claim_id: None,
    };
    let binding = input.claim_binding(&f.owner_ctx, f.primary_book);
    input.claim_id = Some(
        authorization::mint_claim(&f.harness.registry, &f.owner_ctx, &binding)
            .await
            .expect("claim")
            .id,
    );
    let posted = match post_journal(&f.harness.registry, &f.owner_ctx, input)
        .await
        .expect("plain post")
    {
        Execution::Committed { receipt, .. } => receipt.result.expect("result"),
        _ => panic!("plain post should commit"),
    };
    let plain_journal = Uuid::parse_str(posted["journal_id"].as_str().unwrap()).unwrap();
    let reversed = match reverse(plain_journal, "rev-plain")
        .await
        .expect("a plain journal reverses")
    {
        Execution::Committed { receipt, .. } => receipt.result.expect("result"),
        _ => panic!("reversal should commit"),
    };
    assert_eq!(
        reversed["reversal_of"],
        serde_json::json!(plain_journal.to_string())
    );
    assert_eq!(journal_count(&f, f.primary_book).await, 3);
    assert_eq!(
        journal_count(&f, eur).await,
        1,
        "no secondary leg was added"
    );
    for book in [f.primary_book, eur] {
        let (deb, cred) = book_balance(&f, book).await;
        assert_eq!(deb, cred, "book {book} still balances");
    }
}
