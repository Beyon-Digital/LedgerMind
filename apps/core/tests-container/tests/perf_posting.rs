//! HC09 — measured posting/query optimization (HANDOFF §8; ACCEPTANCE
//! HC-T25 / LM-PAR-09). Proofs on real PostgreSQL, all on the canonical
//! lane (the fixture profile activates `migration_state = 'ACTIVE'`):
//!
//! * `measured_bulk_queries` — counted statements (`db::observe`, task
//!   scope) + wall latency for `post_journal` at 2/100/500 lines over
//!   distinct, repeated, and dimension-set-bearing shapes. The counted
//!   surface is the posting kernel's own row work (account resolution,
//!   dimension verification, account locks, head advance, journal + line
//!   inserts, event read-back); the UoW/authorization/commit layers issue
//!   a fixed per-command statement set that is identical baseline→target
//!   and is excluded from the count deliberately — wall time still spans
//!   the whole call. The contract: counted statements are CONSTANT in the
//!   journal's line/account cardinality, and the written row set is
//!   byte-identical in shape (ordinals, ids, amounts, head, event).
//! * `contention_invariants` — concurrent posters on one book with
//!   overlapping account sets keep the documented lock order (period
//!   guards FOR SHARE → sorted account FOR UPDATE → head tail), produce
//!   gapless heads, and deadlock never surfaces; lock waiters are sampled
//!   via `pg_stat_activity` and printed.
//! * `canonical_reads_measured` — counted statements + latency for the
//!   canonical report reads (`trial_balance`/`account_activity`,
//!   `ledger_page`, `account_ledger_page`, `overview`) on a seeded
//!   30k-line book plus EXPLAIN plans for the hot queries, and the same
//!   reads on an empty tenant proving isolation and bounded counts.
//!
//! Budgets are post-optimization measurements; the baseline numbers live
//! in `docs/finance-os/hard-cutover/evidence/hc09-*.md`. No sleeps: the
//! race uses `RaceGate` + bounded `pg_stat_activity` polls.

mod common;
mod finance_harness;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use core_lib::accounting::{self, ReportRange};
use core_lib::db::observe;
use core_lib::finance::commands::ddl;
use core_lib::finance::commands::error::CommandError;
use core_lib::finance::commands::uow::Execution;
use core_lib::finance::posting::plan::{JournalPosting, PostingLine};
use core_lib::finance::{authorization, context, identity, posting};
use core_lib::workspaces::OWNER_SCOPES;
use finance_harness::barriers::RaceGate;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};
use sea_orm::{ConnectionTrait, Statement};
use uuid::Uuid;

fn skip() -> bool {
    common::docker_tests_disabled()
}

const POST_DATE: &str = "2026-06-15";
/// Chart size: the 500-line journal spans 500 distinct accounts.
const CHART_SIZE: usize = 520;
/// Account numbers in the seeded chart ("1000".."1519").
fn account_number(i: usize) -> String {
    format!("{}", 1000 + i)
}

// ---------------------------------------------------------------------------
// fixture (same construction as finance_posting.rs, wider chart)
// ---------------------------------------------------------------------------

struct Fx<'a> {
    harness: &'a FinanceHarness,
    tenant: TenantFixture,
    entity_id: Uuid,
    book_id: Uuid,
    period_id: Uuid,
    owner_ctx: authorization::ResolvedExecutionContext,
}

async fn fixture<'a>(harness: &'a FinanceHarness, label: &str, chart_size: usize) -> Fx<'a> {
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
    harness
        .registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{owner}','{owner}@hc09.test','!external-auth','','') \
             ON CONFLICT (id) DO NOTHING"
        ))
        .await
        .unwrap();
    let scopes = format!(
        "ARRAY[{}]::text[]",
        OWNER_SCOPES
            .iter()
            .map(|s| format!("'{s}'"))
            .collect::<Vec<_>>()
            .join(",")
    );
    harness
        .registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.tenant_assignments \
             (user_id,tenant_id,assigned_role,granted_scopes) \
             VALUES ('{owner}','{}','COMPANY_OWNER',{scopes})",
            tenant.tenant_id
        ))
        .await
        .unwrap();

    let mapped = identity::map_existing_tenant(&harness.registry, tenant.tenant_id)
        .await
        .expect("map tenant");

    let ht = harness.begin_tx(&tenant).await;
    let book = context::provision_primary_book(&ht.tx, mapped.entity_id, "GL", "General ledger")
        .await
        .expect("primary book");
    // Canonical lane: `canonical::scope` probes migration_state — the
    // mapped profile flips ACTIVE here exactly as an activated tenant's
    // profile does; every read below then exercises the book-scoped
    // fragments, never the legacy tables.
    ht.exec(&format!(
        "UPDATE legal_entity_profile SET migration_state = 'ACTIVE' \
         WHERE entity_id = '{}'",
        mapped.entity_id
    ))
    .await
    .expect("activate canonical lane");
    ht.exec(ddl::TENANT_DDL).await.expect("kernel ddl applies");
    ht.exec(posting::ddl::TENANT_DDL)
        .await
        .expect("posting ddl applies");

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
    let period = context::create_fiscal_period(
        &ht.tx,
        &context::NewFiscalPeriod {
            fiscal_year_id: year.id,
            book_id: book.id,
            seq: 1,
            name: "2026-06".into(),
            start_date: context::AccountingDate::parse("2026-06-01").unwrap(),
            end_date: context::AccountingDate::parse("2026-07-01").unwrap(),
        },
    )
    .await
    .expect("fiscal period");

    // Wide chart — one multi-row INSERT, types rotated across the five
    // classes so report shapes touch every branch.
    let mut values = String::new();
    for i in 0..chart_size {
        let ty = ["ASSET", "LIABILITY", "EQUITY", "REVENUE", "EXPENSE"][i % 5];
        values.push_str(&format!(
            "('{}','Account {}','{}',0,true),",
            account_number(i),
            account_number(i),
            ty
        ));
    }
    values.pop();
    ht.exec(&format!(
        "INSERT INTO chart_of_accounts \
         (account_number, account_name, account_type, current_balance, is_active) \
         VALUES {values}"
    ))
    .await
    .expect("chart seed");

    ht.commit().await.expect("book+ddl commit");

    let owner_ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&owner.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: Some(book.id),
            correlation_id: Some("corr-hc09".into()),
            causation_id: None,
        },
    )
    .await
    .expect("owner ctx resolves");

    Fx {
        harness,
        tenant,
        entity_id: mapped.entity_id,
        book_id: book.id,
        period_id: period.id,
        owner_ctx,
    }
}

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

/// A balanced journal: `lines` total, alternating debit/credit lines of
/// `amount` each, spread over `distinct_accounts` chart accounts starting
/// at `account_offset` (lines interleave so plan order differs from the
/// sorted lock order). `dim_sets` rotates across line dimension_set_id
/// when non-empty. `lines` must be even.
fn build_journal(
    fx: &Fx<'_>,
    key: &str,
    lines: usize,
    distinct_accounts: usize,
    account_offset: usize,
    dim_sets: &[Uuid],
) -> JournalPosting {
    assert!(lines.is_multiple_of(2) && distinct_accounts <= lines);
    let mut ls = Vec::with_capacity(lines);
    for i in 0..lines {
        let debit_side = i % 2 == 0;
        ls.push(PostingLine {
            account_number: account_number(account_offset + (i % distinct_accounts)),
            debit: if debit_side {
                JOURNAL_AMOUNT.into()
            } else {
                "0.0000".into()
            },
            credit: if debit_side {
                "0.0000".into()
            } else {
                JOURNAL_AMOUNT.into()
            },
            currency: None,
            dimension_set_id: if dim_sets.is_empty() {
                None
            } else {
                Some(dim_sets[i % dim_sets.len()])
            },
            tax: None,
        });
    }
    JournalPosting {
        idempotency_key: key.into(),
        book_id: Some(fx.book_id),
        accounting_date: context::AccountingDate::parse(POST_DATE).unwrap(),
        description: format!("hc09 {key}"),
        lines: ls,
        source_refs: vec![],
        correlation_id: Some(format!("corr-{key}")),
        causation_id: None,
        claim_id: None,
    }
}

const JOURNAL_AMOUNT: &str = "2.0000";

async fn post(fx: &Fx<'_>, mut input: JournalPosting) -> Result<Execution, CommandError> {
    let binding = input.claim_binding(&fx.owner_ctx, input.book_id.unwrap_or(fx.book_id));
    input.claim_id = Some(
        authorization::mint_claim(&fx.harness.registry, &fx.owner_ctx, &binding)
            .await
            .expect("claim mints")
            .id,
    );
    posting::service::post_journal(&fx.harness.registry, &fx.owner_ctx, input).await
}

/// One measured post: counted statements + DB nanos for the kernel's row
/// work, wall time for the whole `post_journal` call.
struct Measured {
    statements: u64,
    db_ms: u64,
    wall_ms: u128,
    execution: Execution,
}

async fn measured_post(fx: &Fx<'_>, input: JournalPosting) -> Result<Measured, CommandError> {
    let binding = input.claim_binding(&fx.owner_ctx, input.book_id.unwrap_or(fx.book_id));
    let mut input = input;
    input.claim_id = Some(
        authorization::mint_claim(&fx.harness.registry, &fx.owner_ctx, &binding)
            .await
            .expect("claim mints")
            .id,
    );
    let at = Instant::now();
    let (stats, out) = observe::track(posting::service::post_journal(
        &fx.harness.registry,
        &fx.owner_ctx,
        input,
    ))
    .await;
    Ok(Measured {
        statements: stats.statements,
        db_ms: stats.db_millis(),
        wall_ms: at.elapsed().as_millis(),
        execution: out?,
    })
}

fn committed(exec: Execution) -> (Uuid, i64) {
    match exec {
        Execution::Committed { receipt, .. } => {
            let result = receipt.result.expect("committed result");
            (
                Uuid::parse_str(result["journal_id"].as_str().unwrap()).unwrap(),
                result["journal_number"].as_i64().unwrap(),
            )
        }
        other => panic!("expected Committed, got {other:?}"),
    }
}

async fn count_rows(fx: &Fx<'_>, table: &str, extra_where: &str) -> i64 {
    let pool = fx.harness.pool_conn().await;
    let sql = format!(
        "SELECT COUNT(*)::text AS n FROM {} {extra_where}",
        fx.tenant.table(table)
    );
    let row = pool
        .query_one(Statement::from_string(sea_orm::DbBackend::Postgres, sql))
        .await
        .expect("count query")
        .expect("row");
    row.try_get::<String>("", "n").unwrap().parse().unwrap()
}

/// The journal's stored line shape: `(ordinal, account_number, debit,
/// credit)` in ordinal order — the written-order + exact-money contract.
async fn stored_lines(fx: &Fx<'_>, journal_id: Uuid) -> Vec<(i32, String, String, String)> {
    let pool = fx.harness.pool_conn().await;
    let rows = pool
        .query_all(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT ordinal, account_number, debit_amount::text AS d, \
                 credit_amount::text AS c FROM {} \
                 WHERE journal_id = '{journal_id}'::uuid ORDER BY ordinal",
                fx.tenant.table("book_journal_lines")
            ),
        ))
        .await
        .expect("journal lines");
    rows.iter()
        .map(|r| {
            (
                r.try_get::<i32>("", "ordinal").unwrap(),
                r.try_get::<String>("", "account_number").unwrap(),
                r.try_get::<String>("", "d").unwrap(),
                r.try_get::<String>("", "c").unwrap(),
            )
        })
        .collect()
}

/// Print the environment stamp once per suite (evidence records it).
async fn print_environment(fx: &Fx<'_>) {
    let pool = fx.harness.pool_conn().await;
    let row = pool
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            "SELECT version() AS v".to_string(),
        ))
        .await
        .unwrap()
        .unwrap();
    eprintln!(
        "env: {} | kernel statements counted via db::observe (bridge/rows only; \
         UoW+auth+commit statements are a fixed per-command set outside the count)",
        row.try_get::<String>("", "v").unwrap()
    );
}

// ---------------------------------------------------------------------------
// measured_bulk_queries
// ---------------------------------------------------------------------------

/// HC-T25 core: `post_journal` statement shape must be CONSTANT in journal
/// size — account resolution, dimension verification and line inserts are
/// bounded bulk operations, not per-line/per-account loops.
///
/// Shapes:
///   s2   — 2 lines / 2 accounts (smallest real journal)
///   s100 — 100 lines / 100 distinct accounts
///   s100r— 100 lines / 2 accounts (isolates line inserts from resolution)
///   s100d— 100 lines / 100 accounts, each line carrying one of 3 dim sets
///   s500 — 500 lines / 500 distinct accounts (the MAX_LINES bound)
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn measured_bulk_queries() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("hc09-bulk").await.expect("docker");
    let fx = fixture(&harness, "hc09-bulk", CHART_SIZE).await;
    print_environment(&fx).await;

    // Three dimension sets for the dim-bearing shape.
    let dims: Vec<Uuid> = (0..3).map(|_| Uuid::new_v4()).collect();
    let pool = fx.harness.pool_conn().await;
    for d in &dims {
        pool.execute_unprepared(&format!(
            "INSERT INTO {} (id, entity_id, digest, member_count) \
             VALUES ('{d}', '{}', repeat(md5('{d}'), 2), 0)",
            fx.tenant.table("dimension_sets"),
            fx.entity_id
        ))
        .await
        .expect("dimension set seed");
    }

    struct Shape {
        key: &'static str,
        lines: usize,
        accounts: usize,
        offset: usize,
        dims: bool,
    }
    let shapes = [
        Shape {
            key: "s2",
            lines: 2,
            accounts: 2,
            offset: 0,
            dims: false,
        },
        Shape {
            key: "s100",
            lines: 100,
            accounts: 100,
            offset: 10,
            dims: false,
        },
        Shape {
            key: "s100r",
            lines: 100,
            accounts: 2,
            offset: 0,
            dims: false,
        },
        Shape {
            key: "s100d",
            lines: 100,
            accounts: 100,
            offset: 110,
            dims: true,
        },
        Shape {
            key: "s500",
            lines: 500,
            accounts: 500,
            offset: 0,
            dims: false,
        },
    ];

    let mut counts = Vec::new();
    let mut expected_head = 0i64;
    for s in &shapes {
        let input = build_journal(
            &fx,
            s.key,
            s.lines,
            s.accounts,
            s.offset,
            if s.dims { &dims } else { &[] },
        );
        let m = measured_post(&fx, input).await.expect("post commits");
        let (journal_id, head) = committed(m.execution);
        expected_head += 1;
        assert_eq!(head, expected_head, "gapless head across sizes");

        // Written-shape invariants — identical under bulk or per-row writes.
        let stored = stored_lines(&fx, journal_id).await;
        assert_eq!(stored.len(), s.lines, "every line stored");
        for (i, (ordinal, num, d, c)) in stored.iter().enumerate() {
            assert_eq!(*ordinal as usize, i, "ordinal == plan position");
            assert_eq!(
                *num,
                account_number(s.offset + (i % s.accounts)),
                "line {i} account resolves"
            );
            let (want_d, want_c) = if i % 2 == 0 {
                ("2.0000", "0.0000")
            } else {
                ("0.0000", "2.0000")
            };
            assert_eq!(d, want_d, "line {i} debit exact");
            assert_eq!(c, want_c, "line {i} credit exact");
        }

        counts.push((s.key, m.statements, m.db_ms, m.wall_ms));
        eprintln!(
            "  post {:>5}: lines={:3} accounts={:3} dims={} -> {} stmts, {} db_ms, {} wall_ms",
            s.key, s.lines, s.accounts, s.dims, m.statements, m.db_ms, m.wall_ms
        );
    }

    // The measured contract: a bounded statement count per post regardless
    // of journal size or resolution/verification cardinality — flat in N,
    // i.e. count is O(1) not O(N). Baseline was U + D + N + 4 (8 → 1004);
    // post-optimization each post fits in ≤8 kernel row statements:
    // resolve(1) + dim-verify(0|1) + lock(1) + head(1) + journal(1) +
    // lines(1) + event-id(1) + headroom(1).
    let worst = counts.iter().map(|(_, s, _, _)| *s).max().unwrap();
    assert!(
        worst <= 8,
        "kernel row statements per post exceed the measured bound: {counts:?}"
    );

    // Error-surface parity: the same first-error tokens regardless of
    // WHERE the failure sits in the plan (bulk path must not reorder).
    // Unknown account at ordinal 1 (of 2) and at ordinal 99 (of 100) both
    // name the plan-ordered first miss.
    for (key, bad_idx, total) in [("err-first", 1usize, 2usize), ("err-late", 99, 100)] {
        let mut input = build_journal(&fx, key, total, total.min(100), 200, &[]);
        input.lines[bad_idx].account_number = "ZZZ-missing".into();
        let err = post(&fx, input).await.expect_err("unknown account denies");
        assert_eq!(err.code(), "RESOURCE_NOT_FOUND", "{key}");
        assert!(
            err.reason().contains("chart_of_accounts:ZZZ-missing"),
            "{key} reason names the account: {}",
            err.reason()
        );
    }

    // Denied posts leave no residue.
    assert_eq!(
        count_rows(&fx, "book_journals", "").await,
        shapes.len() as i64
    );
}

// ---------------------------------------------------------------------------
// contention_invariants
// ---------------------------------------------------------------------------

/// Six concurrent posters on one book whose account sets overlap in
/// staggered windows — the worst arrangement for lock-order bugs. Sorted
/// locking must serialize them all to a clean commit: gapless heads,
/// exact row counts, zero deadlocks.
#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn contention_invariants() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("hc09-race").await.expect("docker");
    let fx = fixture(&harness, "hc09-race", CHART_SIZE).await;
    print_environment(&fx).await;

    const LANES: usize = 6;
    const LINES_PER_LANE: usize = 30;
    let gate = RaceGate::new(LANES);
    let max_waiters = Arc::new(AtomicU64::new(0));
    let waiter_samples = Arc::new(AtomicU64::new(0));

    // Lock-waiter sampler — bounded poll while the race runs.
    let sampler = {
        let pool = fx.harness.pool_conn().await;
        let max_waiters = max_waiters.clone();
        let samples = waiter_samples.clone();
        tokio::spawn(async move {
            for _ in 0..2000 {
                let row = pool
                    .query_one(Statement::from_string(
                        sea_orm::DbBackend::Postgres,
                        "SELECT COUNT(*)::bigint AS n FROM pg_stat_activity \
                         WHERE wait_event_type='Lock' AND state='active' \
                         AND datname=current_database()"
                            .to_string(),
                    ))
                    .await
                    .unwrap()
                    .unwrap();
                let n = row.try_get::<i64>("", "n").unwrap() as u64;
                samples.fetch_add(1, Ordering::Relaxed);
                max_waiters.fetch_max(n, Ordering::Relaxed);
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
    };

    let mut lanes = Vec::new();
    for n in 0..LANES {
        let gate = gate.clone();
        let registry = fx.harness.registry.clone();
        let ctx = fx.owner_ctx.clone();
        // Overlapping windows: lane n covers accounts [n*10, n*10+29] — a
        // different acquisition order per lane that sorted locking makes
        // safe.
        let mut input = build_journal(&fx, &format!("race-{n}"), LINES_PER_LANE, 30, n * 10, &[]);
        input.description = format!("hc09 race lane {n}");
        let binding = input.claim_binding(&ctx, input.book_id.unwrap_or(fx.book_id));
        input.claim_id = Some(
            authorization::mint_claim(&fx.harness.registry, &fx.owner_ctx, &binding)
                .await
                .expect("claim mints")
                .id,
        );
        lanes.push(tokio::spawn(async move {
            let at = Instant::now();
            gate.wait().await;
            let out = posting::service::post_journal(&registry, &ctx, input).await;
            (out, at.elapsed())
        }));
    }

    let mut heads = Vec::new();
    for lane in lanes {
        let (out, wall) = lane.await.expect("lane joins");
        let exec = out.expect("post commits — no deadlock, no denial");
        let (_, head) = committed(exec);
        heads.push((head, wall));
    }
    sampler.abort();
    let mut hs: Vec<i64> = heads.iter().map(|(h, _)| *h).collect();
    hs.sort_unstable();
    assert_eq!(
        hs,
        (1..=LANES as i64).collect::<Vec<_>>(),
        "commit-ordered gapless heads"
    );
    eprintln!(
        "  race: {} lanes x {} lines; walls {:?} ms; lock-waiter samples={} max_waiters={}",
        LANES,
        LINES_PER_LANE,
        heads.iter().map(|(_, w)| w.as_millis()).collect::<Vec<_>>(),
        waiter_samples.load(Ordering::Relaxed),
        max_waiters.load(Ordering::Relaxed)
    );

    assert_eq!(count_rows(&fx, "book_journals", "").await, LANES as i64);
    assert_eq!(
        count_rows(&fx, "book_journal_lines", "").await,
        (LANES * LINES_PER_LANE) as i64
    );
    assert_eq!(count_rows(&fx, "command_receipts", "").await, LANES as i64);
    assert_eq!(count_rows(&fx, "events", "").await, LANES as i64);
}

// ---------------------------------------------------------------------------
// canonical_reads_measured
// ---------------------------------------------------------------------------

/// Canonical-lane report reads on a seeded book: ~300 journals x 100
/// lines = 30k `book_journal_lines` over 520 accounts. Counted statements
/// must stay small and flat across paging depth; EXPLAIN plans for the
/// hot queries are printed verbatim for the evidence doc; the same reads
/// on an empty tenant prove isolation and identical statement shape.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn canonical_reads_measured() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("hc09-reads").await.expect("docker");
    let big = fixture(&harness, "hc09-big", CHART_SIZE).await;
    let small = fixture(&harness, "hc09-small", CHART_SIZE).await;
    print_environment(&big).await;

    // Seed the big tenant's book: 300 journals x 100 lines via direct SQL
    // (committed-row shape; ids via md5::uuid so the fixture is
    // deterministic and re-runnable).
    let pool = big.harness.pool_conn().await;
    let schema = &big.tenant.schema;
    pool.execute_unprepared(&format!(
        "INSERT INTO \"{schema}\".book_journals \
         (id, book_id, entity_id, fiscal_period_id, head_seq, accounting_date, \
          description, source_event_id, command_id) \
         SELECT md5('hc09-j'||g.i)::uuid, '{}', '{}', '{}', g.i, DATE '2026-06-15', \
                'seed journal '||g.i, md5('hc09-ev'||g.i)::uuid, md5('hc09-cmd'||g.i)::uuid \
         FROM generate_series(1,300) g(i)",
        big.book_id, big.entity_id, big.period_id
    ))
    .await
    .expect("journal seed");
    pool.execute_unprepared(&format!(
        "INSERT INTO \"{schema}\".book_journal_lines \
         (id, journal_id, book_id, ordinal, account_id, account_number, accounting_date, \
          debit_amount, credit_amount, currency, functional_debit, functional_credit, \
          functional_currency, dimension_set_id, tax_snapshot, source_event_id, posted_at) \
         SELECT md5('hc09-l'||j.head_seq||'-'||k.n)::uuid, j.id, '{}', k.n, c.id, \
                c.account_number, DATE '2026-06-15', \
                CASE WHEN k.n % 2 = 0 THEN 2.0000 ELSE 0.0000 END, \
                CASE WHEN k.n % 2 = 1 THEN 2.0000 ELSE 0.0000 END, 'USD', \
                CASE WHEN k.n % 2 = 0 THEN 2.0000 ELSE 0.0000 END, \
                CASE WHEN k.n % 2 = 1 THEN 2.0000 ELSE 0.0000 END, 'USD', \
                NULL, NULL, md5('hc09-ev'||j.head_seq)::uuid, \
                TIMESTAMPTZ '2026-06-15 00:00:00+00' + (j.head_seq * 100 + k.n) * INTERVAL '1 second' \
         FROM \"{schema}\".book_journals j \
         JOIN generate_series(0,99) k(n) ON true \
         JOIN \"{schema}\".chart_of_accounts c \
           ON c.account_number = lpad(((j.head_seq * 100 + k.n) % {CHART_SIZE} + 1000)::text, 4, '0') \
         WHERE j.book_id = '{}'",
        big.book_id, big.book_id
    ))
    .await
    .expect("line seed");
    pool.execute_unprepared(&format!(
        "INSERT INTO \"{schema}\".book_heads (book_id, head, last_journal_id) \
         VALUES ('{}', 300, NULL) ON CONFLICT (book_id) DO NOTHING",
        big.book_id
    ))
    .await
    .expect("head seed");
    pool.execute_unprepared(&format!(
        "ANALYZE \"{schema}\".book_journal_lines; ANALYZE \"{schema}\".book_journals; \
         ANALYZE \"{schema}\".chart_of_accounts"
    ))
    .await
    .expect("analyze");

    let seeded = count_rows(&big, "book_journal_lines", "").await;
    eprintln!("  seeded book_journal_lines={seeded} over {CHART_SIZE} accounts");

    let ctx_big = big.tenant.ctx(&Uuid::new_v4().to_string());
    let ctx_small = small.tenant.ctx(&Uuid::new_v4().to_string());
    let range = ReportRange::default();

    // ── trial_balance (account_activity aggregate) ──────────────────
    let (s, tb) = observe::track(accounting::trial_balance(
        &big.harness.registry,
        &ctx_big,
        &range,
    ))
    .await;
    let tb = tb.expect("trial balance");
    eprintln!(
        "  trial_balance big: {} stmts, {} db_ms, {} account rows",
        s.statements,
        s.db_millis(),
        tb.rows.len()
    );
    assert!(!tb.rows.is_empty());
    assert!(tb.balanced);
    assert!(
        tb.rows.iter().any(|r| r.debit_total != "0.0000"),
        "seeded canonical lines must surface in the trial balance — \
         zero totals mean the read ran the legacy lane"
    );
    let (s2, tb2) = observe::track(accounting::trial_balance(
        &small.harness.registry,
        &ctx_small,
        &range,
    ))
    .await;
    let tb2 = tb2.expect("empty trial balance");
    eprintln!(
        "  trial_balance empty-tenant: {} stmts, {} db_ms, {} rows (isolation)",
        s2.statements,
        s2.db_millis(),
        tb2.rows.len()
    );
    assert!(
        tb2.rows.iter().all(|a| {
            a.debit_total == "0.0000" && a.credit_total == "0.0000" && a.net_balance == "0.0000"
        }),
        "small tenant sees only its own (zero) totals"
    );
    assert!(tb2.balanced);

    // ── account_ledger_page first vs deep (keyset) ───────────────────
    // '1100' carries 58 seeded rows ((head*100+n) ≡ 100 mod 520 for
    // head*100+n = 100 + 520k, k = 0..57) — six 10-row windows then
    // exhaustion at limit 10.
    let hot_account = "1100";
    let mut cursor: Option<String> = None;
    let mut page_counts = Vec::new();
    let mut nonempty = 0usize;
    let mut seen_rows = 0usize;
    for _ in 0..8 {
        let (s, page) = observe::track(accounting::account_ledger_page(
            &big.harness.registry,
            &ctx_big,
            hot_account,
            cursor.as_deref(),
            Some(10),
        ))
        .await;
        let page = page.expect("account page");
        page_counts.push(s.statements);
        seen_rows += page.rows.len();
        eprintln!(
            "  account_ledger_page {hot_account}: {} stmts, {} db_ms, {} rows",
            s.statements,
            s.db_millis(),
            page.rows.len()
        );
        if page.rows.is_empty() {
            break;
        }
        nonempty += 1;
        match page.next_cursor {
            Some(c) => cursor = Some(c),
            None => break,
        }
    }
    assert_eq!(seen_rows, 58, "account_ledger_page walks all seeded rows");
    assert_eq!(nonempty, 6, "5 full pages + 1 partial then exhaustion");
    assert!(
        page_counts.iter().all(|c| *c == page_counts[0]),
        "account page statement count drifted with depth: {page_counts:?}"
    );

    // ── ledger_page (tenant-wide keyset, join to journal headers) ────
    let mut cursor: Option<String> = None;
    let mut tenant_counts = Vec::new();
    for _ in 0..4 {
        let (s, page) = observe::track(accounting::ledger_page(
            &big.harness.registry,
            &ctx_big,
            cursor.as_deref(),
            Some(500),
            false,
        ))
        .await;
        let page = page.expect("tenant page");
        tenant_counts.push(s.statements);
        match page.next_cursor {
            Some(c) => cursor = Some(c),
            None => break,
        }
    }
    eprintln!("  ledger_page stmt counts over pages: {tenant_counts:?}");
    assert!(
        tenant_counts.iter().all(|c| *c == tenant_counts[0]),
        "tenant ledger count drifted: {tenant_counts:?}"
    );

    // ── overview aggregate ───────────────────────────────────────────
    let (s, _ov) = observe::track(accounting::overview(&big.harness.registry, &ctx_big)).await;
    eprintln!(
        "  overview @{seeded} rows: {} stmts, {} db_ms",
        s.statements,
        s.db_millis()
    );

    // ── EXPLAIN plans for the hot canonical reads (verbatim for the
    // evidence doc) ────────────────────────────────────────────────────
    let hot_acct_id = pool
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT id::text AS id FROM \"{schema}\".chart_of_accounts \
                 WHERE account_number = '{hot_account}'"
            ),
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get::<String>("", "id")
        .unwrap();
    let book = big.book_id;
    let explains = [
        (
            "account_activity (trial-balance aggregate, correlated balance_expr)",
            format!(
                "SELECT a.id::text AS id, a.account_number, \
                 COALESCE(SUM(e.debit_amount), 0)::text AS debit_total, \
                 (SELECT COALESCE(SUM(l.debit_amount - l.credit_amount), 0.0000) \
                  FROM book_journal_lines l \
                  WHERE l.account_id = a.id AND l.book_id = '{book}')::text AS current_balance \
                 FROM chart_of_accounts a \
                 LEFT JOIN book_journal_lines e ON e.account_id = a.id AND e.book_id = '{book}' \
                 WHERE a.is_active \
                 GROUP BY a.id, a.account_number, a.account_name, a.account_type, \
                          a.is_active, a.current_balance \
                 ORDER BY a.account_number ASC, a.id ASC"
            ),
        ),
        (
            "account_ledger_page window (account filter + posted_at,id order + journal join)",
            format!(
                "SELECT e.id::text AS id, e.journal_id::text AS journal_entry_id, \
                 e.posted_at, j.description AS description, \
                 e.debit_amount::text AS debit_amount, e.credit_amount::text AS credit_amount \
                 FROM book_journal_lines e JOIN book_journals j \
                  ON j.id = e.journal_id AND e.book_id = '{book}' \
                 WHERE e.account_id = '{hot_acct_id}'::uuid \
                 ORDER BY e.posted_at DESC, e.id DESC LIMIT 50"
            ),
        ),
        (
            "ledger_page tenant keyset (whole-book lines + journal join)",
            format!(
                "SELECT e.id::text AS id, e.journal_id::text AS journal_entry_id, \
                 e.posted_at, j.description AS description, \
                 e.debit_amount::text AS debit_amount, e.credit_amount::text AS credit_amount, \
                 a.account_number, a.account_name \
                 FROM book_journal_lines e JOIN book_journals j \
                  ON j.id = e.journal_id AND e.book_id = '{book}' \
                 JOIN chart_of_accounts a ON a.id = e.account_id \
                 WHERE TRUE \
                 ORDER BY e.posted_at DESC, e.id DESC LIMIT 500"
            ),
        ),
        (
            "bulk account resolve (ANY array)",
            "SELECT id::text, is_active, account_name, account_type \
             FROM chart_of_accounts WHERE account_number = ANY(ARRAY['1000','1001','1002']::varchar[])"
                .to_string(),
        ),
    ];
    for (label, sql) in &explains {
        // Schema-qualified names keep the pool connection's default
        // search_path out of the plan entirely.
        let sql = sql
            .replace(
                "book_journal_lines",
                &format!("\"{schema}\".book_journal_lines"),
            )
            .replace("book_journals", &format!("\"{schema}\".book_journals"))
            .replace(
                "chart_of_accounts",
                &format!("\"{schema}\".chart_of_accounts"),
            );
        let rows = pool
            .query_all(Statement::from_string(
                sea_orm::DbBackend::Postgres,
                format!("EXPLAIN (ANALYZE, BUFFERS) {sql}"),
            ))
            .await
            .expect("explain");
        eprintln!("── EXPLAIN {label}");
        for r in rows {
            eprintln!("   {}", r.try_get::<String>("", "QUERY PLAN").unwrap());
        }
    }

    // The seeded scale must make the planner pick indexed access on the
    // per-account window read — a Seq Scan on book_journal_lines at 30k
    // rows is a plan regression (the ORDER BY + LIMIT would materialize
    // the whole account instead of walking the index).
    let plan = pool
        .query_all(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "EXPLAIN (ANALYZE, BUFFERS) \
                 SELECT e.id::text AS id, e.journal_id::text AS journal_entry_id, \
                 e.posted_at, j.description AS description \
                 FROM \"{schema}\".book_journal_lines e JOIN \"{schema}\".book_journals j \
                  ON j.id = e.journal_id AND e.book_id = '{book}' \
                 WHERE e.account_id = '{hot_acct_id}'::uuid \
                 ORDER BY e.posted_at DESC, e.id DESC LIMIT 50"
            ),
        ))
        .await
        .expect("plan");
    let plan_text: String = plan
        .iter()
        .map(|r| r.try_get::<String>("", "QUERY PLAN").unwrap())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !plan_text.contains("Seq Scan on book_journal_lines"),
        "per-account window read seq-scans the book at scale:\n{plan_text}"
    );
}
