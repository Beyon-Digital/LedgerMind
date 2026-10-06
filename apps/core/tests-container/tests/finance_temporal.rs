//! X03 real-Postgres proofs for the temporal report-snapshot + source
//! lineage lane (handoff §15.2, §17.4, §25; contracts/v1 pagination +
//! cutoff metadata):
//!
//! - the two clocks are orthogonal: a backdated posting (`accounting_date`
//!   below the window, `head_seq` above the pinned watermark) changes the
//!   "as accounted for" view and can never enter a pinned page; a
//!   post-dated posting is the mirror;
//! - paged browsing is consistent: a snapshot token (the heads vector,
//!   plus manifest_id when captured) anchors every page — a concurrent
//!   backdated posting between pages cannot produce contradictory
//!   opening balances (proven with a `RaceGate` interleave, no sleeps);
//! - manifests record all declared cutoffs/versions (entity/book set,
//!   currencies, policy + projection versions, both clocks, coverage)
//!   and dedupe by content identity;
//! - lineage drills figure → journal lines → journal → command receipt /
//!   effects → source event → migration disposition → evidence edges →
//!   reversal parent, with honest `present:false` absence markers and a
//!   POSTED/BACKFILLED/PARTIAL/UNKNOWN verdict;
//! - honest legacy boundaries: `NEEDS_REVIEW`/`UNSUPPORTED` sources and
//!   windows before the retained horizon read `PARTIAL_HISTORY`; a
//!   journal with no command lineage is `UNKNOWN` — never fabricated;
//! - manifests are immutable read-side artifacts (append-only triggers
//!   reject UPDATE/DELETE) and the read perimeter is capability-gated
//!   (`report:export` to capture, `audit:read` to read) — no domain
//!   mutation path.
//!
//! The lane is wired in via the `#[path]` include + `finance::temporal`
//! shim below — identical bytes to the post-registration build; shared
//! lanes resolve through `core_lib` re-exports (already merged).

mod common;
mod finance_harness;

use std::sync::Arc;

// ---- crate-path shims for the #[path]-included temporal module ---------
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
    pub mod reporting {
        pub mod sme {
            pub use core_lib::finance::reporting::sme::*;
        }
    }
    // `crate::finance::temporal::*` inside the lane resolves here —
    // identical to the post-wiring `pub mod temporal;` line.
    pub mod temporal {
        pub use crate::temporal::*;
    }
}

#[allow(dead_code)]
#[path = "../../src/finance/temporal/mod.rs"]
pub mod temporal;

use sea_orm::{ConnectionTrait, Statement};
use uuid::Uuid;

use core_lib::finance::{authorization, context, evidence, identity, posting};
use core_lib::workspaces::OWNER_SCOPES;
use finance_harness::assertions::{assert_state_unchanged, snapshot_financial_state};
use finance_harness::barriers::RaceGate;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};
use posting::plan::{JournalPosting, PostingLine};
use temporal::service;
use temporal::types::*;

fn skip() -> bool {
    common::docker_tests_disabled()
}

const POST_DATE: &str = "2026-06-15";
const BACK_DATE: &str = "2026-03-10";
const FUTURE_DATE: &str = "2026-12-20";
const WINDOW_FROM: &str = "2026-01-01";
const CUTOFF: &str = "2026-06-30";

fn date(s: &str) -> context::AccountingDate {
    context::AccountingDate::parse(s).unwrap()
}

// ---------------------------------------------------------------------------
// fixture
// ---------------------------------------------------------------------------

struct Fx<'a> {
    harness: &'a FinanceHarness,
    tenant: TenantFixture,
    entity_id: Uuid,
    book_id: Uuid,
    period_id: Uuid,
    owner_ctx: authorization::ResolvedExecutionContext,
    auditor_ctx: authorization::ResolvedExecutionContext,
    entry_ctx: authorization::ResolvedExecutionContext,
    viewer_ctx: authorization::ResolvedExecutionContext,
}

async fn catalog_insert_user(h: &FinanceHarness, user: Uuid) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@x03.test','!external-auth','','') \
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
    format!("'{{{}}}'", scopes.join(","))
}

async fn resolve(
    harness: &FinanceHarness,
    tenant: &TenantFixture,
    user: &Uuid,
    entity_id: Uuid,
    book_id: Option<Uuid>,
) -> authorization::ResolvedExecutionContext {
    authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&user.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(entity_id),
            book_id,
            correlation_id: Some("corr-x03".into()),
            causation_id: None,
        },
    )
    .await
    .expect("resolve ctx")
}

/// Pool tenant + catalog/authz DDL + memberships + mapped entity +
/// primary book + kernel/posting/evidence/migration/temporal DDL + one
/// wide OPEN fiscal period + seeded chart.
async fn fixture<'a>(harness: &'a FinanceHarness, label: &str) -> Fx<'a> {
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
    let entry = Uuid::new_v4();
    let viewer = Uuid::new_v4();
    for u in [owner, auditor, entry, viewer] {
        catalog_insert_user(harness, u).await;
    }
    catalog_assign(
        harness,
        owner,
        tenant.tenant_id,
        "COMPANY_OWNER",
        &scopes_sql(OWNER_SCOPES),
    )
    .await;
    catalog_assign(
        harness,
        auditor,
        tenant.tenant_id,
        "EXTERNAL_AUDITOR",
        &scopes_sql(&["ledger:read"]),
    )
    .await;
    // DATA_ENTRY holds `report:export` (capture) but never `audit:read`
    // (reads) — the asymmetric gate the capability tests rely on.
    catalog_assign(
        harness,
        entry,
        tenant.tenant_id,
        "DATA_ENTRY",
        &scopes_sql(&["ledger:read", "ledger:write"]),
    )
    .await;
    // Empty granted scopes → every required-scope check fails → zero
    // capabilities, deny by default.
    catalog_assign(
        harness,
        viewer,
        tenant.tenant_id,
        "EXTERNAL_AUDITOR",
        &scopes_sql(&[]),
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
        core_lib::finance::posting::ddl::TENANT_DDL,
        core_lib::finance::evidence::ddl::TENANT_DDL,
        core_lib::finance::migration::ddl::TENANT_DDL,
        temporal::ddl::TENANT_DDL,
    ] {
        ht.exec(ddl).await.expect("tenant ddl applies");
    }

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
    let period = context::create_fiscal_period(
        &ht.tx,
        &context::NewFiscalPeriod {
            fiscal_year_id: year.id,
            book_id: book.id,
            seq: 1,
            name: "2026".into(),
            start_date: date("2026-01-01"),
            end_date: date("2027-01-01"),
        },
    )
    .await
    .expect("fiscal period");

    ht.exec(
        "INSERT INTO chart_of_accounts \
         (account_number, account_name, account_type, current_balance, is_active) \
         VALUES \
         ('1000','Cash','ASSET',0,true), \
         ('2000','Accounts receivable','ASSET',0,true), \
         ('4000','Revenue','REVENUE',0,true), \
         ('5000','Expense','EXPENSE',0,true)",
    )
    .await
    .expect("chart seed");

    ht.commit().await.expect("fixture commit");

    let entity_id = mapped.entity_id;
    let owner_ctx = resolve(harness, &tenant, &owner, entity_id, Some(book.id)).await;
    let auditor_ctx = resolve(harness, &tenant, &auditor, entity_id, Some(book.id)).await;
    let entry_ctx = resolve(harness, &tenant, &entry, entity_id, Some(book.id)).await;
    let viewer_ctx = resolve(harness, &tenant, &viewer, entity_id, Some(book.id)).await;
    Fx {
        harness,
        tenant,
        entity_id,
        book_id: book.id,
        period_id: period.id,
        owner_ctx,
        auditor_ctx,
        entry_ctx,
        viewer_ctx,
    }
}

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

fn posting_input(
    fx: &Fx<'_>,
    key: &str,
    on: &str,
    debit_acct: &str,
    credit_acct: &str,
) -> JournalPosting {
    JournalPosting {
        idempotency_key: key.into(),
        book_id: Some(fx.book_id),
        accounting_date: date(on),
        description: format!("x03 proof posting {key}"),
        lines: vec![
            PostingLine {
                account_number: debit_acct.into(),
                debit: "100.0000".into(),
                credit: "0.0000".into(),
                currency: None,
                dimension_set_id: None,
                tax: None,
            },
            PostingLine {
                account_number: credit_acct.into(),
                debit: "0.0000".into(),
                credit: "100.0000".into(),
                currency: None,
                dimension_set_id: None,
                tax: None,
            },
        ],
        source_refs: vec![],
        correlation_id: Some(format!("corr-{key}")),
        causation_id: None,
        claim_id: None,
    }
}

/// Post and return the committed journal id.
async fn post(fx: &Fx<'_>, input: JournalPosting) -> Uuid {
    let mut input = input;
    // LM-PAR-02: `journal.post` is claim-required.
    let binding = input.claim_binding(&fx.owner_ctx, input.book_id.unwrap_or(fx.book_id));
    input.claim_id = Some(
        authorization::mint_claim(&fx.harness.registry, &fx.owner_ctx, &binding)
            .await
            .expect("claim mints")
            .id,
    );
    let out = posting::service::post_journal(&fx.harness.registry, &fx.owner_ctx, input)
        .await
        .expect("post commits");
    let core_lib::finance::commands::uow::Execution::Committed { receipt, .. } = out else {
        panic!("expected committed execution");
    };
    receipt
        .business_ids
        .as_array()
        .and_then(|a| {
            a.iter()
                .find(|b| b["kind"].as_str() == Some("journal"))
                .and_then(|b| b["id"].as_str())
                .map(str::to_string)
        })
        .and_then(|s| Uuid::parse_str(&s).ok())
        .expect("journal business id")
}

async fn count_rows(fx: &Fx<'_>, table: &str, cond: &str) -> i64 {
    let conn = fx.harness.pool_conn().await;
    let sql = format!(
        "SELECT COUNT(*)::text AS n FROM {} {cond}",
        fx.tenant.table(table)
    );
    conn.query_one(Statement::from_string(
        sea_orm::DatabaseBackend::Postgres,
        sql,
    ))
    .await
    .expect("count query")
    .and_then(|r| r.try_get::<String>("", "n").ok())
    .and_then(|s| s.parse().ok())
    .expect("count parses")
}

async fn account_id_of(fx: &Fx<'_>, number: &str) -> Uuid {
    let conn = fx.harness.pool_conn().await;
    conn.query_one(Statement::from_string(
        sea_orm::DatabaseBackend::Postgres,
        format!(
            "SELECT id::text AS a FROM {} WHERE account_number = '{number}'",
            fx.tenant.table("chart_of_accounts")
        ),
    ))
    .await
    .expect("account lookup")
    .and_then(|r| r.try_get::<String>("", "a").ok())
    .and_then(|s| Uuid::parse_str(&s).ok())
    .expect("account id parses")
}

fn activity_spec(fx: &Fx<'_>, manifest_id: Option<Uuid>) -> ActivitySpec {
    ActivitySpec {
        book_id: Some(fx.book_id),
        from: Some(date(WINDOW_FROM)),
        to: date(CUTOFF),
        manifest_id,
        account_id: None,
        currency: None,
        cursor: None,
        limit: None,
    }
}

fn lines_spec(fx: &Fx<'_>, manifest_id: Option<Uuid>) -> LinesSpec {
    LinesSpec {
        book_id: Some(fx.book_id),
        from: None,
        to: None,
        manifest_id,
        account_id: None,
        currency: None,
        cursor: None,
        limit: None,
    }
}

fn capture_spec(fx: &Fx<'_>) -> CaptureSpec {
    CaptureSpec {
        report_kind: "x03.proof".into(),
        book_id: Some(fx.book_id),
        window_from: Some(date(WINDOW_FROM)),
        accounting_cutoff: date(CUTOFF),
    }
}

async fn capture(
    fx: &Fx<'_>,
    ctx: &authorization::ResolvedExecutionContext,
    key: &str,
    spec: CaptureSpec,
) -> serde_json::Value {
    let out = service::capture_snapshot(&fx.harness.registry, ctx, key, spec)
        .await
        .expect("capture commits");
    let core_lib::finance::commands::uow::Execution::Committed { receipt, .. } = out else {
        panic!("expected committed execution");
    };
    receipt.result.as_ref().expect("receipt result").clone()
}

fn manifest_id_of(capture_result: &serde_json::Value) -> Uuid {
    Uuid::parse_str(
        capture_result["manifest"]["manifest_id"]
            .as_str()
            .expect("manifest_id"),
    )
    .expect("manifest_id parses")
}

async fn head_of(fx: &Fx<'_>, book_id: Uuid) -> i64 {
    let conn = fx.harness.pool_conn().await;
    conn.query_one(Statement::from_string(
        sea_orm::DatabaseBackend::Postgres,
        format!(
            "SELECT head::text AS h FROM {} WHERE book_id = '{book_id}'",
            fx.tenant.table("book_heads")
        ),
    ))
    .await
    .expect("head query")
    .and_then(|r| r.try_get::<String>("", "h").ok())
    .and_then(|s| s.parse().ok())
    .unwrap_or(0)
}

fn row_journal_ids(page: &serde_json::Value) -> Vec<String> {
    page["rows"]
        .as_array()
        .expect("rows array")
        .iter()
        .filter_map(|r| r["journal_id"].as_str().map(str::to_string))
        .collect()
}

// ===========================================================================
// proofs
// ===========================================================================

/// §15.2 headline: a backdated posting changes the "as accounted for
/// date D" view only — a manifest-pinned or cursor-anchored read keeps
/// the committed picture byte-for-byte; the fresh view sees it.
#[tokio::test]
async fn backdated_posting_changes_accounting_view_only() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("x03-backdate").await.expect("docker");
    let fx = fixture(&harness, "x03-backdate").await;

    let j1 = post(&fx, posting_input(&fx, "k1", POST_DATE, "1000", "4000")).await;
    let head1 = head_of(&fx, fx.book_id).await;
    assert_eq!(head1, 1);

    // The recorded cutoff BEFORE the backdated posting exists.
    let captured = capture(&fx, &fx.auditor_ctx, "cap-1", capture_spec(&fx)).await;
    let mid = manifest_id_of(&captured);

    // The backdated posting: accounting 2026-03-10 (inside the window),
    // head_seq 2 (> the pinned head 1).
    let j2 = post(&fx, posting_input(&fx, "k2", BACK_DATE, "2000", "4000")).await;
    assert_eq!(head_of(&fx, fx.book_id).await, 2);

    // -- "as known at recorded cutoff T" — pinned views cannot see it.
    let pinned_lines = service::journal_lines(
        &fx.harness.registry,
        &fx.auditor_ctx,
        lines_spec(&fx, Some(mid)),
    )
    .await
    .expect("pinned lines");
    let ids = row_journal_ids(&pinned_lines);
    assert!(ids.contains(&j1.to_string()), "j1 visible under pin");
    assert!(
        !ids.contains(&j2.to_string()),
        "backdated j2 can never enter a pinned page"
    );
    assert_eq!(
        pinned_lines["manifest_id"].as_str().unwrap(),
        mid.to_string()
    );

    let pinned_activity = service::account_activity(
        &fx.harness.registry,
        &fx.auditor_ctx,
        activity_spec(&fx, Some(mid)),
    )
    .await
    .expect("pinned activity");
    // Account 2000 has NO row under the pin — the backdated posting is
    // the only thing that ever touched it.
    let acct2000 = account_id_of(&fx, "2000").await;
    let has_2000 = pinned_activity["rows"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["account_id"].as_str() == Some(&acct2000.to_string()));
    assert!(!has_2000, "pinned view excludes backdated rows");

    // -- "as accounted for date D" — the fresh view folds it in.
    let fresh_activity = service::account_activity(
        &fx.harness.registry,
        &fx.auditor_ctx,
        activity_spec(&fx, None),
    )
    .await
    .expect("fresh activity");
    let row2000 = fresh_activity["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["account_id"].as_str() == Some(&acct2000.to_string()))
        .expect("fresh view shows backdated account");
    assert_eq!(row2000["window_debit"].as_str().unwrap(), "100.0000");

    let fresh_lines =
        service::journal_lines(&fx.harness.registry, &fx.auditor_ctx, lines_spec(&fx, None))
            .await
            .expect("fresh lines");
    assert!(row_journal_ids(&fresh_lines).contains(&j2.to_string()));
}

/// §17.4: the snapshot token anchors every page — a concurrent backdated
/// posting between pages produces identical opening balances (the same
/// committed picture), never a contradictory one.
#[tokio::test]
async fn paged_snapshot_consistent_under_concurrent_backdate() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("x03-paging").await.expect("docker");
    let fx = fixture(&harness, "x03-paging").await;

    // 4 journals → 4 (account, currency) groups; page size 2 forces
    // three pages across the account set.
    for (n, debit) in [(1, "1000"), (2, "2000"), (3, "5000"), (4, "1000")] {
        post(
            &fx,
            posting_input(&fx, &format!("seq-{n}"), POST_DATE, debit, "4000"),
        )
        .await;
    }
    let captured = capture(&fx, &fx.auditor_ctx, "cap-p", capture_spec(&fx)).await;
    let mid = manifest_id_of(&captured);

    // Page 1 — 2 rows, cursor minted under the pinned heads.
    let mut spec = activity_spec(&fx, Some(mid));
    spec.limit = Some(2);
    let page1 = service::account_activity(&fx.harness.registry, &fx.auditor_ctx, spec.clone())
        .await
        .expect("page1");
    assert!(page1["page"]["has_more"].as_bool().unwrap());
    let cursor1 = page1["page"]["next_cursor"].as_str().unwrap().to_string();

    // A backdated posting commits between pages while page 2 is in
    // flight (two gates, no sleeps). The post targets account 5000 —
    // which only appears on page 2 — so any leak would contradict
    // that page's opening balance.
    let registry = Arc::clone(&fx.harness.registry);
    let auditor = fx.auditor_ctx.clone();
    let owner = fx.owner_ctx.clone();
    let book_id = fx.book_id;
    let g1 = RaceGate::new(2);
    let g2 = RaceGate::new(2);

    let page2_fut = {
        let g1 = g1.clone();
        let g2 = g2.clone();
        let registry = Arc::clone(&registry);
        async move {
            g1.wait().await; // poster released; page 2 races the commit
            let mut s = activity_spec_from(book_id, mid);
            s.cursor = Some(cursor1);
            let page2 = service::account_activity(&registry, &auditor, s)
                .await
                .expect("page2");
            g2.wait().await;
            page2
        }
    };
    let post_fut = {
        let g1 = g1.clone();
        let g2 = g2.clone();
        let registry = Arc::clone(&registry);
        async move {
            g1.wait().await;
            // Backdated mid-read: accounting 2026-03-10 < window, head
            // lands above the pinned vector — 5000's opening would move
            // if the page were computed under a fresh head.
            let mut input = posting_input_book(book_id, "racing-back", BACK_DATE, "2000", "5000");
            input.description = "concurrent backdate".into();
            // LM-PAR-02: mint the claim bound to this posting's digest.
            let binding = input.claim_binding(&owner, book_id);
            input.claim_id = Some(
                authorization::mint_claim(&registry, &owner, &binding)
                    .await
                    .expect("claim mints")
                    .id,
            );
            posting::service::post_journal(&registry, &owner, input)
                .await
                .expect("backdated post commits");
            g2.wait().await;
        }
    };
    let (page2, _) = tokio::join!(page2_fut, post_fut);
    assert_eq!(page2["manifest_id"].as_str().unwrap(), mid.to_string());
    assert!(!page2["page"]["has_more"].as_bool().unwrap());

    // The whole paged set matches a fresh single-page read taken under
    // the same manifest — same manifest = same picture, even though
    // the concurrent post committed between page 1 and page 2.
    let mut one = activity_spec(&fx, Some(mid));
    one.limit = Some(500);
    let unpaged = service::account_activity(&fx.harness.registry, &fx.auditor_ctx, one)
        .await
        .expect("unpaged");
    let paged: Vec<serde_json::Value> = page1["rows"]
        .as_array()
        .unwrap()
        .iter()
        .chain(page2["rows"].as_array().unwrap().iter())
        .cloned()
        .collect();
    assert_eq!(&paged, unpaged["rows"].as_array().unwrap());

    // Every page carries the identical pinned heads vector — the
    // recorded-clock authority never drifted mid-browse.
    for page in [&page1, &page2] {
        assert_eq!(page["recorded_heads"], unpaged["recorded_heads"]);
    }

    // Line-level mirror of the same guarantee: all journal_lines pages
    // fetched AFTER the post land, pinned to the manifest, contain no
    // trace of the backdated journal (its head_seq is above the heads
    // vector) and reproduce the unpaged manifest read exactly.
    let mut ls = lines_spec(&fx, Some(mid));
    ls.limit = Some(3);
    let mut line_rows: Vec<serde_json::Value> = Vec::new();
    loop {
        let page = service::journal_lines(&fx.harness.registry, &fx.auditor_ctx, ls.clone())
            .await
            .expect("lines page");
        line_rows.extend(page["rows"].as_array().unwrap().iter().cloned());
        match page["page"]["next_cursor"].as_str() {
            Some(c) => ls.cursor = Some(c.to_string()),
            None => break,
        }
    }
    let mut wide = lines_spec(&fx, Some(mid));
    wide.limit = Some(500);
    let unpaged_lines = service::journal_lines(&fx.harness.registry, &fx.auditor_ctx, wide)
        .await
        .expect("unpaged lines");
    assert_eq!(&line_rows, unpaged_lines["rows"].as_array().unwrap());
    assert_eq!(line_rows.len(), 8, "4 committed journals x 2 lines");
    let racing = line_rows
        .iter()
        .any(|r| r["journal_description"].as_str() == Some("concurrent backdate"));
    assert!(!racing, "backdated posting never enters a pinned page");
}

fn activity_spec_from(book_id: Uuid, manifest_id: Uuid) -> ActivitySpec {
    ActivitySpec {
        book_id: Some(book_id),
        from: Some(date(WINDOW_FROM)),
        to: date(CUTOFF),
        manifest_id: Some(manifest_id),
        account_id: None,
        currency: None,
        cursor: None,
        limit: Some(2),
    }
}

fn posting_input_book(
    book_id: Uuid,
    key: &str,
    on: &str,
    debit_acct: &str,
    credit_acct: &str,
) -> JournalPosting {
    JournalPosting {
        idempotency_key: key.into(),
        book_id: Some(book_id),
        accounting_date: date(on),
        description: format!("x03 racing {key}"),
        lines: vec![
            PostingLine {
                account_number: debit_acct.into(),
                debit: "100.0000".into(),
                credit: "0.0000".into(),
                currency: None,
                dimension_set_id: None,
                tax: None,
            },
            PostingLine {
                account_number: credit_acct.into(),
                debit: "0.0000".into(),
                credit: "100.0000".into(),
                currency: None,
                dimension_set_id: None,
                tax: None,
            },
        ],
        source_refs: vec![],
        correlation_id: None,
        causation_id: None,
        claim_id: None,
    }
}

/// The manifest records every declared cutoff and version — entity/book
/// set, currencies, policy + projection versions, both clocks, coverage —
/// and content-identical captures dedupe to the same row.
#[tokio::test]
async fn manifest_records_cutoffs_versions_and_dedupes() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("x03-manifest").await.expect("docker");
    let fx = fixture(&harness, "x03-manifest").await;

    post(&fx, posting_input(&fx, "k1", POST_DATE, "1000", "4000")).await;
    let captured = capture(&fx, &fx.auditor_ctx, "cap-m", capture_spec(&fx)).await;
    let m = &captured["manifest"];
    let mid = manifest_id_of(&captured);

    assert_eq!(m["spec_version"].as_str().unwrap(), SPEC_VERSION);
    assert_eq!(m["entity_id"].as_str().unwrap(), fx.entity_id.to_string());
    assert_eq!(m["report_kind"].as_str().unwrap(), "x03.proof");
    assert_eq!(m["window_from"].as_str().unwrap(), WINDOW_FROM);
    assert_eq!(m["accounting_cutoff"].as_str().unwrap(), CUTOFF);

    // Book set: exactly our primary book.
    let books = m["books"].as_array().unwrap();
    assert_eq!(books.len(), 1);
    assert_eq!(
        books[0]["book_id"].as_str().unwrap(),
        fx.book_id.to_string()
    );
    assert_eq!(books[0]["code"].as_str().unwrap(), "GL");
    assert_eq!(books[0]["lifecycle"].as_str().unwrap(), "ACTIVE");

    // Recorded cutoff: per-book committed heads — head 1 after one post.
    let heads = m["recorded_heads"].as_array().unwrap();
    assert_eq!(
        heads
            .iter()
            .find(|h| h["book_id"].as_str() == Some(&fx.book_id.to_string()))
            .and_then(|h| h["head"].as_i64()),
        Some(1)
    );
    assert!(m["recorded_at"].as_str().unwrap().len() > 10);
    assert!(!m["pg_snapshot"].as_str().unwrap().is_empty());

    // Currencies + versions actually recorded.
    assert_eq!(
        m["currencies"].as_array().unwrap(),
        &vec![serde_json::Value::String("USD".into())]
    );
    assert_eq!(
        m["policy_versions"]["functional_currency"]
            .as_str()
            .unwrap(),
        "USD"
    );
    assert!(m["policy_versions"]["profile_version"].is_string());
    assert_eq!(
        m["projection_versions"]["finance.posting"]
            .as_str()
            .unwrap(),
        "posting/v1"
    );
    assert_eq!(
        m["projection_versions"]["finance.temporal"]
            .as_str()
            .unwrap(),
        SPEC_VERSION
    );
    assert!(m["coverage"]["books"].as_array().unwrap().len() == 1);
    assert!(!m["content_digest"].as_str().unwrap().is_empty());
    assert!(!captured["deduplicated"].as_bool().unwrap());

    // Same facts → same manifest id → dedupe, never a second row.
    let again = capture(&fx, &fx.auditor_ctx, "cap-m2", capture_spec(&fx)).await;
    assert_eq!(manifest_id_of(&again), mid);
    assert!(again["deduplicated"].as_bool().unwrap());
    assert_eq!(count_rows(&fx, "temporal_snapshot_manifests", "").await, 1);

    // get/list round-trip.
    let got = service::get_manifest(&fx.harness.registry, &fx.auditor_ctx, mid)
        .await
        .expect("get manifest");
    assert_eq!(got["manifest_id"].as_str().unwrap(), mid.to_string());
    let listed = service::list_manifests(
        &fx.harness.registry,
        &fx.auditor_ctx,
        Some("x03.proof"),
        None,
    )
    .await
    .expect("list manifests");
    assert_eq!(listed["manifests"].as_array().unwrap().len(), 1);
}

/// Figure → source drilldown: journal lines → journal → receipt/effects
/// → source event → migration disposition → evidence edges → reversal
/// parent. Every hop carries `present` — absence is reported, never
/// fabricated.
#[tokio::test]
async fn lineage_drilldown_resolves_figure_to_source() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("x03-lineage").await.expect("docker");
    let fx = fixture(&harness, "x03-lineage").await;

    let jid = post(&fx, posting_input(&fx, "k-lin", POST_DATE, "1000", "4000")).await;

    // A P09 evidence edge onto the journal entry.
    let evidence_id = Uuid::new_v4();
    {
        let ht = fx.harness.begin_tx(&fx.tenant).await;
        ht.exec(&format!(
            "INSERT INTO evidence_objects \
             (evidence_id, entity_id, document_type, origin_channel, source_bucket, \
              source_object_key, checksum_sha256, source_owner_kind, source_owner_id, \
              created_by_kind, created_by_id) \
             VALUES ('{evidence_id}', '{}', 'invoice', 'API', 'vault', 'x03/invoice.pdf', \
                     'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', \
                     'entity', '{}', 'USER', '{}')",
            fx.entity_id,
            fx.entity_id,
            fx.owner_ctx.principal().id()
        ))
        .await
        .expect("evidence object seed");
        ht.commit().await.unwrap();
    }
    evidence::service::assert_link(
        &fx.harness.registry,
        &fx.owner_ctx,
        "ev-link-1",
        evidence::types::LinkInput {
            evidence_id,
            link_kind: evidence::types::LinkKind::Supporting,
            target_kind: evidence::types::TargetKind::JournalEntry,
            target_id: jid,
            effect_index: None,
            detail: serde_json::json!({}),
        },
    )
    .await
    .expect("evidence link asserts");

    let out = service::lineage_drilldown(
        &fx.harness.registry,
        &fx.auditor_ctx,
        LineageSpec {
            journal_id: Some(jid),
            line_id: None,
            manifest_id: None,
            account_id: None,
            bound_at_manifest: false,
        },
    )
    .await
    .expect("lineage");

    assert_eq!(out["report"].as_str().unwrap(), "temporal.lineage");
    let journals = out["journals"].as_array().unwrap();
    assert_eq!(journals.len(), 1);
    let j = &journals[0];
    assert!(j["journal"]["present"].as_bool().unwrap());
    assert_eq!(
        j["journal"]["row"]["journal_id"].as_str().unwrap(),
        jid.to_string()
    );
    // both clocks on the journal hop
    assert_eq!(
        j["journal"]["row"]["accounting_date"].as_str().unwrap(),
        POST_DATE
    );
    assert_eq!(j["journal"]["row"]["head_seq"].as_i64().unwrap(), 1);
    assert_eq!(j["lines"].as_array().unwrap().len(), 2);
    assert!(j["command"]["present"].as_bool().unwrap());
    assert_eq!(j["command"]["state"].as_str().unwrap(), "SUCCEEDED");
    assert_eq!(j["command"]["operation"].as_str().unwrap(), "journal.post");
    assert!(!j["effects"].as_array().unwrap().is_empty());
    assert!(j["source_event"]["present"].as_bool().unwrap());
    assert_eq!(
        j["source_event"]["aggregate_id"].as_str().unwrap(),
        jid.to_string()
    );
    assert!(!j["migration"]["present"].as_bool().unwrap());
    let links = j["evidence_links"].as_array().unwrap();
    assert_eq!(links.len(), 1);
    assert_eq!(
        links[0]["evidence_id"].as_str().unwrap(),
        evidence_id.to_string()
    );
    assert_eq!(links[0]["target_kind"].as_str().unwrap(), "JOURNAL_ENTRY");
    assert_eq!(j["provenance"].as_str().unwrap(), "POSTED");
    assert!(!out["truncated"].as_bool().unwrap());
    assert!(out["chain"].as_array().unwrap().len() >= 4);

    // A line-scoped figure resolves to its journal too.
    let line_id = {
        let conn = fx.harness.pool_conn().await;
        conn.query_one(Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            format!(
                "SELECT id::text AS l FROM {} WHERE journal_id = '{jid}' AND ordinal = 0",
                fx.tenant.table("book_journal_lines")
            ),
        ))
        .await
        .expect("line lookup")
        .and_then(|r| r.try_get::<String>("", "l").ok())
        .and_then(|s| Uuid::parse_str(&s).ok())
        .expect("line id")
    };
    let out2 = service::lineage_drilldown(
        &fx.harness.registry,
        &fx.auditor_ctx,
        LineageSpec {
            journal_id: None,
            line_id: Some(line_id),
            manifest_id: None,
            account_id: None,
            bound_at_manifest: false,
        },
    )
    .await
    .expect("line lineage");
    assert_eq!(
        out2["journals"][0]["journal"]["row"]["journal_id"]
            .as_str()
            .unwrap(),
        jid.to_string()
    );
}

/// Honest legacy boundaries (§15.2): unknown-provenance journals are
/// marked UNKNOWN, migration-rejected sources mark coverage
/// PARTIAL_HISTORY, and a manifest+account figure without matching rows
/// resolves to an empty honest result — nothing invented.
#[tokio::test]
async fn legacy_unknown_sources_are_marked_not_invented() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("x03-legacy").await.expect("docker");
    let fx = fixture(&harness, "x03-legacy").await;

    // A planted journal+lines with random uuid command/event references
    // — no receipt, no event, no migration row: provenance UNKNOWN.
    let planted_journal = Uuid::new_v4();
    let planted_line = Uuid::new_v4();
    let planted_event = Uuid::new_v4();
    let acct1000 = account_id_of(&fx, "1000").await;
    {
        let ht = fx.harness.begin_tx(&fx.tenant).await;
        ht.exec(&format!(
            "INSERT INTO book_journals \
             (id, book_id, entity_id, fiscal_period_id, head_seq, accounting_date, \
              description, source_event_id, command_id) \
             VALUES ('{planted_journal}', '{}', '{}', '{}', 900, '{POST_DATE}', \
                     'planted legacy row', '{planted_event}', '{}')",
            fx.book_id,
            fx.entity_id,
            fx.period_id,
            Uuid::new_v4(),
        ))
        .await
        .expect("planted journal");
        ht.exec(&format!(
            "INSERT INTO book_journal_lines \
             (id, journal_id, book_id, ordinal, account_id, account_number, \
              accounting_date, debit_amount, credit_amount, currency, \
              functional_debit, functional_credit, functional_currency, source_event_id) \
             VALUES ('{planted_line}', '{planted_journal}', '{}', 0, '{acct1000}', '1000', \
                     '{POST_DATE}', 50.0000, 0.0000, 'USD', 50.0000, 0.0000, 'USD', '{}')",
            fx.book_id,
            Uuid::new_v4(),
        ))
        .await
        .expect("planted line");
        ht.commit().await.unwrap();
    }

    let out = service::lineage_drilldown(
        &fx.harness.registry,
        &fx.auditor_ctx,
        LineageSpec {
            journal_id: Some(planted_journal),
            line_id: None,
            manifest_id: None,
            account_id: None,
            bound_at_manifest: false,
        },
    )
    .await
    .expect("planted lineage");
    let j = &out["journals"][0];
    assert!(j["journal"]["present"].as_bool().unwrap());
    assert!(!j["command"]["present"].as_bool().unwrap());
    assert!(!j["source_event"]["present"].as_bool().unwrap());
    assert!(!j["migration"]["present"].as_bool().unwrap());
    assert_eq!(j["evidence_links"].as_array().unwrap().len(), 0);
    assert_eq!(j["provenance"].as_str().unwrap(), "UNKNOWN");

    // Migration dispositions: NEEDS_REVIEW + UNSUPPORTED rows mark the
    // book's coverage PARTIAL_HISTORY — surfaced, never reconstructed.
    let op = Uuid::new_v4();
    {
        let ht = fx.harness.begin_tx(&fx.tenant).await;
        ht.exec(&format!(
            "INSERT INTO migration_operations \
             (operation_id, entity_id, kind, migration_key, batch_size) \
             VALUES ('{op}', '{}', 'GL_IMPORT', 'x03-legacy', 100)",
            fx.entity_id
        ))
        .await
        .expect("migration operation");
        for (i, disp) in ["NEEDS_REVIEW", "UNSUPPORTED", "MAPPED"].iter().enumerate() {
            let (journal, event) = if *disp == "MAPPED" {
                (format!("'{planted_journal}'"), format!("'{planted_event}'"))
            } else {
                ("NULL".into(), format!("'{}'", Uuid::new_v4()))
            };
            ht.exec(&format!(
                "INSERT INTO migration_event_map \
                 (source_event_id, operation_id, disposition, journal_id) \
                 VALUES ({event}, '{op}', '{disp}', {journal})"
            ))
            .await
            .unwrap_or_else(|e| panic!("map row {i}: {e}"));
        }
        ht.commit().await.unwrap();
    }

    // A window reaching below the retained horizon + unresolved sources:
    // the coverage block says PARTIAL_HISTORY out loud.
    let cov = service::coverage_report(
        &fx.harness.registry,
        &fx.auditor_ctx,
        CoverageSpec {
            book_id: Some(fx.book_id),
        },
    )
    .await
    .expect("coverage");
    let block = &cov["coverage"]["books"][0];
    assert_eq!(block["migration"]["needs_review"].as_i64().unwrap(), 1);
    assert_eq!(block["migration"]["unsupported"].as_i64().unwrap(), 1);
    assert_eq!(block["migration"]["unresolved"].as_i64().unwrap(), 2);
    assert_eq!(block["status"].as_str().unwrap(), "PARTIAL_HISTORY");
    assert_eq!(
        cov["coverage"]["status"].as_str().unwrap(),
        "PARTIAL_HISTORY"
    );

    // The MAPPED row upgrades the planted journal to BACKFILLED lineage
    // (explicit migration map marker beats every other classification).
    let out = service::lineage_drilldown(
        &fx.harness.registry,
        &fx.auditor_ctx,
        LineageSpec {
            journal_id: Some(planted_journal),
            line_id: None,
            manifest_id: None,
            account_id: None,
            bound_at_manifest: false,
        },
    )
    .await
    .expect("mapped lineage");
    assert_eq!(
        out["journals"][0]["provenance"].as_str().unwrap(),
        "BACKFILLED"
    );
    assert!(out["journals"][0]["migration"]["present"]
        .as_bool()
        .unwrap());
    assert_eq!(
        out["journals"][0]["migration"]["disposition"]
            .as_str()
            .unwrap(),
        "MAPPED"
    );

    // A manifest+account figure naming an account that never posted:
    // honest empty set, not an invented picture.
    let captured = capture(&fx, &fx.auditor_ctx, "cap-l", capture_spec(&fx)).await;
    let mid = manifest_id_of(&captured);
    let acct5000 = account_id_of(&fx, "5000").await;
    let empty = service::lineage_drilldown(
        &fx.harness.registry,
        &fx.auditor_ctx,
        LineageSpec {
            journal_id: None,
            line_id: None,
            manifest_id: Some(mid),
            account_id: Some(acct5000),
            bound_at_manifest: true,
        },
    )
    .await
    .expect("empty figure");
    assert_eq!(empty["journals"].as_array().unwrap().len(), 0);
    assert!(!empty["truncated"].as_bool().unwrap());

    // A window before the retained horizon reads as
    // window_precedes_retained_history on the manifest's coverage.
    let m = &captured["manifest"];
    let mblock = &m["coverage"]["books"][0];
    assert!(mblock["window_precedes_retained_history"]
        .as_bool()
        .unwrap());
}

/// The mirror of the backdate: a post-dated journal (accounting_date >
/// cutoff) committed BEFORE capture is inside the recorded bound yet
/// outside the accounting fold — the two bounds are independent.
#[tokio::test]
async fn postdated_posting_is_the_recorded_only_mirror() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("x03-postdate").await.expect("docker");
    let fx = fixture(&harness, "x03-postdate").await;

    let j_in = post(&fx, posting_input(&fx, "k-in", POST_DATE, "1000", "4000")).await;
    // Accounting date 2026-12-20 > the 2026-06-30 cutoff — committed
    // BEFORE the manifest exists.
    let j_future = post(
        &fx,
        posting_input(&fx, "k-fut", FUTURE_DATE, "2000", "4000"),
    )
    .await;
    let captured = capture(&fx, &fx.auditor_ctx, "cap-d", capture_spec(&fx)).await;
    let mid = manifest_id_of(&captured);

    // Accounting fold (to=2026-06-30): the future-dated journal is
    // excluded even though it was committed before capture.
    let activity = service::account_activity(
        &fx.harness.registry,
        &fx.auditor_ctx,
        activity_spec(&fx, Some(mid)),
    )
    .await
    .expect("activity");
    let j2000 = account_id_of(&fx, "2000").await;
    let has_2000 = activity["rows"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["account_id"].as_str() == Some(&j2000.to_string()));
    assert!(
        !has_2000,
        "post-dated posting excluded from accounting fold"
    );

    // Recorded view with no accounting bounds: both journals present —
    // the committed prefix at the pinned watermark includes it.
    let mut ls = lines_spec(&fx, Some(mid));
    let lines = service::journal_lines(&fx.harness.registry, &fx.auditor_ctx, ls.clone())
        .await
        .expect("recorded lines");
    let ids = row_journal_ids(&lines);
    assert!(ids.contains(&j_in.to_string()));
    assert!(ids.contains(&j_future.to_string()));

    // Accounting-bound lines at the cutoff: only the in-window journal.
    ls.to = Some(date(CUTOFF));
    let windowed = service::journal_lines(&fx.harness.registry, &fx.auditor_ctx, ls)
        .await
        .expect("windowed lines");
    let wids = row_journal_ids(&windowed);
    assert!(wids.contains(&j_in.to_string()));
    assert!(!wids.contains(&j_future.to_string()));
}

/// Snapshot manifests are read-side artifacts + immutable version rows:
/// UPDATE/DELETE hit the append-only trigger; the reads never touch
/// domain state.
#[tokio::test]
async fn manifests_are_immutable_and_reads_write_nothing() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("x03-immutable").await.expect("docker");
    let fx = fixture(&harness, "x03-immutable").await;

    let jid = post(&fx, posting_input(&fx, "k-imm", POST_DATE, "1000", "4000")).await;
    let captured = capture(&fx, &fx.auditor_ctx, "cap-i", capture_spec(&fx)).await;
    let mid = manifest_id_of(&captured);

    // The append-only guard rejects UPDATE and DELETE.
    let conn = fx.harness.pool_conn().await;
    let upd = conn
        .execute_unprepared(&format!(
            "UPDATE {} SET report_kind = 'tampered' WHERE manifest_id = '{mid}'",
            fx.tenant.table("temporal_snapshot_manifests")
        ))
        .await;
    let err = upd.expect_err("update must fail");
    assert!(
        err.to_string().contains("append_only_violation"),
        "unexpected: {err}"
    );
    let del = conn
        .execute_unprepared(&format!(
            "DELETE FROM {} WHERE manifest_id = '{mid}'",
            fx.tenant.table("temporal_snapshot_manifests")
        ))
        .await;
    let err = del.expect_err("delete must fail");
    assert!(
        err.to_string().contains("append_only_violation"),
        "unexpected: {err}"
    );

    // Every read is a pure read — the whole read perimeter leaves
    // financial state byte-identical (receipts/effects included).
    let before = snapshot_financial_state(&conn, &fx.tenant.schema)
        .await
        .expect("snap before");
    service::account_activity(
        &fx.harness.registry,
        &fx.auditor_ctx,
        activity_spec(&fx, Some(mid)),
    )
    .await
    .expect("activity");
    service::journal_lines(
        &fx.harness.registry,
        &fx.auditor_ctx,
        lines_spec(&fx, Some(mid)),
    )
    .await
    .expect("lines");
    service::lineage_drilldown(
        &fx.harness.registry,
        &fx.auditor_ctx,
        LineageSpec {
            journal_id: Some(jid),
            line_id: None,
            manifest_id: None,
            account_id: None,
            bound_at_manifest: false,
        },
    )
    .await
    .expect("lineage");
    service::coverage_report(
        &fx.harness.registry,
        &fx.auditor_ctx,
        CoverageSpec { book_id: None },
    )
    .await
    .expect("coverage");
    service::get_manifest(&fx.harness.registry, &fx.auditor_ctx, mid)
        .await
        .expect("get");
    service::list_manifests(&fx.harness.registry, &fx.auditor_ctx, None, None)
        .await
        .expect("list");
    let after = snapshot_financial_state(&conn, &fx.tenant.schema)
        .await
        .expect("snap after");
    assert_state_unchanged(&before, &after);
    // And the manifest table itself gained nothing.
    assert_eq!(count_rows(&fx, "temporal_snapshot_manifests", "").await, 1);
}

/// Cursor guards: a token only replays the identical picture it was
/// minted for — wrong report, drifted filter, or malformed bytes are
/// FORBIDDEN, never silently reshaped.
#[tokio::test]
async fn snapshot_tokens_reject_forgery_and_drift() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("x03-cursor").await.expect("docker");
    let fx = fixture(&harness, "x03-cursor").await;

    for n in 0..4 {
        post(
            &fx,
            posting_input(&fx, &format!("c{n}"), POST_DATE, "1000", "4000"),
        )
        .await;
    }

    // Mint a real token via page 1 of journal_lines.
    let mut ls = lines_spec(&fx, None);
    ls.limit = Some(2);
    let page1 = service::journal_lines(&fx.harness.registry, &fx.auditor_ctx, ls.clone())
        .await
        .expect("page1");
    let tok = page1["page"]["next_cursor"].as_str().unwrap().to_string();

    // Same spec + token → a valid next page.
    ls.cursor = Some(tok.clone());
    let page2 = service::journal_lines(&fx.harness.registry, &fx.auditor_ctx, ls)
        .await
        .expect("page2");
    assert!(!page2["rows"].as_array().unwrap().is_empty());

    // Same token, drifted filter (to now bounded) → FORBIDDEN.
    let mut drift = lines_spec(&fx, None);
    drift.limit = Some(2);
    drift.to = Some(date("2026-06-20"));
    drift.cursor = Some(tok.clone());
    let err = service::journal_lines(&fx.harness.registry, &fx.auditor_ctx, drift)
        .await
        .expect_err("drifted filter must fail");
    assert_eq!(err.code(), "FORBIDDEN");

    // Same token on the wrong report → FORBIDDEN.
    let mut cross = activity_spec(&fx, None);
    cross.limit = Some(2);
    cross.cursor = Some(tok.clone());
    let err = service::account_activity(&fx.harness.registry, &fx.auditor_ctx, cross)
        .await
        .expect_err("cross-report token must fail");
    assert_eq!(err.code(), "FORBIDDEN");

    // Malformed bytes → FORBIDDEN.
    let mut bad = lines_spec(&fx, None);
    bad.cursor = Some("@@@not-base64@@@".into());
    let err = service::journal_lines(&fx.harness.registry, &fx.auditor_ctx, bad)
        .await
        .expect_err("garbage token must fail");
    assert_eq!(err.code(), "FORBIDDEN");

    // Foreign-entity token — mint a token on a second tenant, replay it
    // here → FORBIDDEN (entity binding, not secrecy).
    let tenant2 = fx.harness.pool_tenant("x03-cursor-b").await;
    let fx2 = {
        // Second fixture on the same harness: a fully wired second tenant.
        let t2 = tenant2.clone();
        let owner2 = Uuid::new_v4();
        catalog_insert_user(fx.harness, owner2).await;
        catalog_assign(
            fx.harness,
            owner2,
            t2.tenant_id,
            "EXTERNAL_AUDITOR",
            &scopes_sql(&["ledger:read"]),
        )
        .await;
        let pool2 = fx.harness.pool_conn().await;
        pool2
            .execute_unprepared(&format!(
                "INSERT INTO {} (base_currency,country,fiscal_year_start_month,business_type) \
                 VALUES ('USD','US',1,'service')",
                t2.table("workspace_preferences")
            ))
            .await
            .expect("workspace preferences seed 2");
        let mapped2 = identity::map_existing_tenant(&fx.harness.registry, t2.tenant_id)
            .await
            .expect("map tenant2");
        let ht = fx.harness.begin_tx(&t2).await;
        let book2 = context::provision_primary_book(&ht.tx, mapped2.entity_id, "GL", "GL")
            .await
            .expect("book2");
        for ddl in [
            core_lib::finance::commands::ddl::TENANT_DDL,
            core_lib::finance::posting::ddl::TENANT_DDL,
            temporal::ddl::TENANT_DDL,
        ] {
            ht.exec(ddl).await.expect("ddl2");
        }
        let year2 = context::create_fiscal_year(
            &ht.tx,
            &context::NewFiscalYear {
                book_id: book2.id,
                code: "FY26".into(),
                start_date: date("2026-01-01"),
                end_date: date("2027-01-01"),
            },
        )
        .await
        .expect("fy2");
        context::create_fiscal_period(
            &ht.tx,
            &context::NewFiscalPeriod {
                fiscal_year_id: year2.id,
                book_id: book2.id,
                seq: 1,
                name: "2026".into(),
                start_date: date("2026-01-01"),
                end_date: date("2027-01-01"),
            },
        )
        .await
        .expect("period2");
        ht.exec(
            "INSERT INTO chart_of_accounts \
             (account_number, account_name, account_type, current_balance, is_active) \
             VALUES ('1000','Cash','ASSET',0,true), ('4000','Revenue','REVENUE',0,true)",
        )
        .await
        .expect("chart2");
        ht.commit().await.unwrap();
        (
            resolve(fx.harness, &t2, &owner2, mapped2.entity_id, Some(book2.id)).await,
            book2.id,
        )
    };
    let (ctx2, book2) = fx2;
    // Post once in tenant2 (owner ctx is auditor role — DATA the entry
    // needs journal:post… auditor lacks it, so post as tenant2 via a
    // COMPANY_OWNER — but posting ctx needs membership: create one).
    let owner2 = Uuid::new_v4();
    catalog_insert_user(fx.harness, owner2).await;
    catalog_assign(
        fx.harness,
        owner2,
        tenant2.tenant_id,
        "COMPANY_OWNER",
        &scopes_sql(OWNER_SCOPES),
    )
    .await;
    // entity_memberships mirrors tenant_assignments only at map time —
    // the late member needs a direct mirror row.
    fx.harness
        .registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.entity_memberships \
             (entity_id,user_id,role,granted_scopes) \
             VALUES ('{}','{owner2}','COMPANY_OWNER',{})",
            ctx2.entity_id(),
            scopes_sql(OWNER_SCOPES)
        ))
        .await
        .unwrap();
    let owner2_ctx = resolve(fx.harness, &tenant2, &owner2, ctx2.entity_id(), Some(book2)).await;
    let mut inp = posting_input_book(book2, "t2-1", POST_DATE, "1000", "4000");
    inp.description = "tenant2 post".into();
    // LM-PAR-02: claim bound to the tenant-2 context + digest.
    let binding = inp.claim_binding(&owner2_ctx, book2);
    inp.claim_id = Some(
        authorization::mint_claim(&fx.harness.registry, &owner2_ctx, &binding)
            .await
            .expect("claim mints")
            .id,
    );
    posting::service::post_journal(&fx.harness.registry, &owner2_ctx, inp)
        .await
        .expect("tenant2 post");
    let mut ls2 = lines_spec(&fx, None);
    ls2.book_id = Some(book2);
    ls2.limit = Some(1);
    let p2_page1 = service::journal_lines(&fx.harness.registry, &ctx2, ls2)
        .await
        .expect("tenant2 page1");
    let foreign_tok = p2_page1["page"]["next_cursor"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    // tenant2 may have ≤2 lines; skip when no cursor was minted.
    if !foreign_tok.is_empty() {
        let mut forged = lines_spec(&fx, None);
        forged.cursor = Some(foreign_tok);
        let err = service::journal_lines(&fx.harness.registry, &fx.auditor_ctx, forged)
            .await
            .expect_err("foreign-entity token must fail");
        assert_eq!(err.code(), "FORBIDDEN");
    }
}

/// Capability contract (§8.1): `report:export` gates capture,
/// `audit:read` gates every read — an auditor can do both, a data-entry
/// principal can capture but never read, an unknown role gets nothing.
#[tokio::test]
async fn capability_gates_hold_on_every_surface() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("x03-caps").await.expect("docker");
    let fx = fixture(&harness, "x03-caps").await;

    post(&fx, posting_input(&fx, "k-cap", POST_DATE, "1000", "4000")).await;

    // DATA_ENTRY: capture is report:export → allowed.
    let captured = service::capture_snapshot(
        &fx.harness.registry,
        &fx.entry_ctx,
        "cap-e",
        capture_spec(&fx),
    )
    .await
    .expect("data entry may capture");
    let core_lib::finance::commands::uow::Execution::Committed { .. } = captured else {
        panic!("capture committed");
    };

    // …but every read requires audit:read, which DATA_ENTRY lacks.
    for call in ["lines", "activity", "coverage"] {
        let err = match call {
            "lines" => {
                service::journal_lines(&fx.harness.registry, &fx.entry_ctx, lines_spec(&fx, None))
                    .await
                    .expect_err("entry lines denied")
            }
            "activity" => service::account_activity(
                &fx.harness.registry,
                &fx.entry_ctx,
                activity_spec(&fx, None),
            )
            .await
            .expect_err("entry activity denied"),
            _ => service::coverage_report(
                &fx.harness.registry,
                &fx.entry_ctx,
                CoverageSpec { book_id: None },
            )
            .await
            .expect_err("entry coverage denied"),
        };
        assert_eq!(err.code(), "FORBIDDEN", "{call} should deny");
    }
    let err = service::lineage_drilldown(
        &fx.harness.registry,
        &fx.entry_ctx,
        LineageSpec {
            journal_id: Some(Uuid::new_v4()),
            line_id: None,
            manifest_id: None,
            account_id: None,
            bound_at_manifest: false,
        },
    )
    .await
    .expect_err("entry lineage denied");
    assert_eq!(err.code(), "FORBIDDEN");

    // Unknown role: nothing at all.
    let err = service::capture_snapshot(
        &fx.harness.registry,
        &fx.viewer_ctx,
        "cap-v",
        capture_spec(&fx),
    )
    .await
    .expect_err("viewer capture denied");
    assert_eq!(err.code(), "FORBIDDEN");
    let err = service::journal_lines(&fx.harness.registry, &fx.viewer_ctx, lines_spec(&fx, None))
        .await
        .expect_err("viewer read denied");
    assert_eq!(err.code(), "FORBIDDEN");

    // Book-scope mismatch is FORBIDDEN, never silently swapped.
    let mut bad = activity_spec(&fx, None);
    bad.book_id = Some(Uuid::new_v4());
    let err = service::account_activity(&fx.harness.registry, &fx.auditor_ctx, bad)
        .await
        .expect_err("foreign book denied");
    assert_eq!(err.code(), "FORBIDDEN");
}

/// Validation guards: inverted windows and out-of-range limits fail
/// closed as FORBIDDEN.
#[tokio::test]
async fn spec_validation_fails_closed() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("x03-spec").await.expect("docker");
    let fx = fixture(&harness, "x03-spec").await;

    let mut s = activity_spec(&fx, None);
    s.from = Some(date("2026-07-01"));
    s.to = date("2026-06-30");
    let err = service::account_activity(&fx.harness.registry, &fx.auditor_ctx, s)
        .await
        .expect_err("inverted window");
    assert_eq!(err.code(), "FORBIDDEN");

    let mut s = activity_spec(&fx, None);
    s.limit = Some(0);
    let err = service::account_activity(&fx.harness.registry, &fx.auditor_ctx, s)
        .await
        .expect_err("zero limit");
    assert_eq!(err.code(), "FORBIDDEN");

    let mut s = capture_spec(&fx);
    s.report_kind = "bad kind!".into();
    let err = service::capture_snapshot(&fx.harness.registry, &fx.auditor_ctx, "cap-bad", s)
        .await
        .expect_err("malformed report kind");
    assert_eq!(err.code(), "FORBIDDEN");

    let missing = service::get_manifest(&fx.harness.registry, &fx.auditor_ctx, Uuid::new_v4())
        .await
        .expect_err("unknown manifest");
    assert_eq!(missing.code(), "RESOURCE_NOT_FOUND");

    // Lineage requires exactly one figure selector.
    let err = service::lineage_drilldown(
        &fx.harness.registry,
        &fx.auditor_ctx,
        LineageSpec {
            journal_id: Some(Uuid::new_v4()),
            line_id: Some(Uuid::new_v4()),
            manifest_id: None,
            account_id: None,
            bound_at_manifest: false,
        },
    )
    .await
    .expect_err("ambiguous figure");
    assert_eq!(err.code(), "FORBIDDEN");
}
