//! P02 — deterministic race proofs on real PostgreSQL.
//!
//! Two layers:
//!
//! 1. **Staged race** — N staged commits parked at a [`RaceGate`] between the
//!    head read and the INSERT (the hook points of `ledger::commit`'s real
//!    statement sequence). The contested interleave is enforced by the
//!    barrier, never by a sleep: every racer observes `head = 0`, all contend
//!    for `version = 1`, and `unique_aggregate_version` guarantees exactly
//!    one winner.
//! 2. **End-to-end race** — N spawned tasks through the real
//!    `resolve_target` → `with_tenant_connection` → `ledger::commit` path.
//!    The property is interleave-independent: exactly one success, every
//!    loser a `version conflict` failure outcome (never an Err), one event.

mod common;
mod finance_harness;

use core_lib::errors::PersistenceError;
use core_lib::ledger::projections::BOOK_JOURNAL_ENTRY;
use finance_harness::assertions::{
    assert_unchanged, event_count, scoped_rows, snapshot_balances, snapshot_financial_state,
};
use finance_harness::fixtures::FinanceHarness;
use finance_harness::payloads::journal_commit;
use finance_harness::staged::{run_staged_commit_race, StageOutcome, StagedCommitSpec};
use uuid::Uuid;

const RACERS: usize = 8;
const ROUNDS: usize = 3;

fn count_where(outcomes: &[StageOutcome], pred: impl Fn(&StageOutcome) -> bool) -> usize {
    outcomes.iter().filter(|o| pred(o)).count()
}

/// Repeated staged races — each round exposes fresh scheduling variability;
/// the unique-index backstop yields exactly one winner EVERY round.
#[tokio::test]
async fn staged_commit_race_single_winner_every_round() {
    let Some(h) = FinanceHarness::boot("race_staged").await else {
        return;
    };
    let tenant = h.pool_tenant("race-pool").await;
    let conn = h.pool_conn().await;

    for round in 0..ROUNDS {
        let aggregate = Uuid::new_v4();
        let before = snapshot_financial_state(&conn, &tenant.schema)
            .await
            .expect("snapshot");
        let specs = (0..RACERS)
            .map(|i| {
                StagedCommitSpec::faithful(
                    "race-user",
                    BOOK_JOURNAL_ENTRY,
                    aggregate,
                    1,
                    serde_json::json!({"amount": "100.0000", "racer": i}),
                    Some(Uuid::new_v4()),
                )
            })
            .collect();
        let outcomes = run_staged_commit_race(&h, &tenant, specs, Some(0)).await;

        let committed = count_where(&outcomes, |o| matches!(o, StageOutcome::Committed { .. }));
        let blocked = count_where(&outcomes, |o| matches!(o, StageOutcome::UniqueViolation(_)));
        assert_eq!(
            committed, 1,
            "round {round}: exactly one winner, got {outcomes:#?}"
        );
        assert_eq!(
            committed + blocked,
            RACERS,
            "round {round}: every loser must hit the unique backstop, got {outcomes:#?}"
        );

        let after = snapshot_financial_state(&conn, &tenant.schema)
            .await
            .expect("snapshot");
        // Staged writes are events-only; balances must be untouched.
        assert_unchanged(&before.balances, &after.balances, "balances");
        assert_eq!(
            after.events.rows.len(),
            round + 1,
            "round {round}: one committed event per round: {:?}",
            after.events.rows
        );
        assert!(
            after.events.rows[round].contains("|1|"),
            "round {round}: winner wrote version 1: {:?}",
            after.events.rows[round]
        );
    }

    h.shutdown().await;
}

/// The same staged race against an ENTERPRISE_SILO tenant (dedicated DSN
/// routing) — the backstop is engine-level and holds across tiers.
#[tokio::test]
async fn staged_commit_race_on_silo_tenant() {
    let Some(h) = FinanceHarness::boot("race_silo").await else {
        return;
    };
    let silo = h.silo_tenant("race-silo").await;
    let aggregate = Uuid::new_v4();
    let specs = (0..RACERS)
        .map(|i| {
            StagedCommitSpec::faithful(
                "silo-racer",
                BOOK_JOURNAL_ENTRY,
                aggregate,
                1,
                serde_json::json!({"amount": "1.0000", "racer": i}),
                Some(Uuid::new_v4()),
            )
        })
        .collect();
    let outcomes = run_staged_commit_race(&h, &silo, specs, Some(0)).await;
    assert_eq!(
        count_where(&outcomes, |o| matches!(o, StageOutcome::Committed { .. })),
        1,
        "silo race: exactly one winner: {outcomes:#?}"
    );
    assert_eq!(
        count_where(&outcomes, |o| !matches!(o, StageOutcome::Committed { .. })),
        RACERS - 1,
        "silo race: losers surfaced real outcomes: {outcomes:#?}"
    );
    h.shutdown().await;
}

/// End-to-end: RACERS real `ledger::commit` calls race one stream through
/// the real routing + transaction machinery. Exactly one commits; every
/// loser returns the version-conflict failure outcome — never `Err`, never
/// a torn write, never an advanced version.
#[tokio::test]
async fn real_commit_race_exactly_one_winner() {
    let Some(h) = FinanceHarness::boot("race_commit").await else {
        return;
    };
    let tenant = h.pool_tenant("race-commit").await;
    let target =
        core_lib::db::routing::resolve_target(h.registry.as_ref(), &tenant.ctx("race-user"))
            .await
            .expect("target resolves");
    let aggregate = Uuid::new_v4();

    let mut handles = Vec::with_capacity(RACERS);
    for _ in 0..RACERS {
        let registry = h.registry.clone();
        let target = target.clone();
        let cmd = journal_commit(
            "race-user",
            aggregate,
            0,
            "1100",
            "2100",
            "100.0000",
            Some(Uuid::new_v4()),
        );
        handles.push(tokio::spawn(async move {
            core_lib::db::with_tenant_connection(&registry, target, |tx| {
                Box::pin(async move {
                    core_lib::ledger::commit(tx, cmd)
                        .await
                        .map_err(|e| PersistenceError::Storage(e.to_string()))
                })
            })
            .await
        }));
    }

    let mut wins = 0usize;
    let mut dump = Vec::new();
    for handle in handles {
        let outcome = handle.await.expect("join").expect("commit path completes");
        dump.push(format!("{outcome:?}"));
        if outcome.success {
            wins += 1;
            assert_eq!(outcome.dynamic_version, 1, "{outcome:?}");
            assert!(!outcome.deduplicated, "{outcome:?}");
        } else {
            assert!(
                outcome.tracking_error.contains("version conflict"),
                "loser must be a version-conflict outcome: {outcome:?}"
            );
            assert!(!outcome.deduplicated, "{outcome:?}");
            assert_eq!(outcome.dynamic_version, 0, "{outcome:?}");
        }
    }
    assert_eq!(
        wins, 1,
        "exactly one winner across {RACERS} racers: {dump:?}"
    );

    let conn = h.pool_conn().await;
    assert_eq!(
        event_count(&conn, &tenant.schema).await.expect("count"),
        1,
        "exactly one event appended"
    );

    // HC11: `ledger::commit` is append-only — the retired projection path
    // (chart auto-upsert + projected rows) must not fire even on a winning
    // commit. Both write surfaces stay empty; `commands::uow` is the only
    // journal writer.
    let balances = snapshot_balances(&conn, &tenant.schema)
        .await
        .expect("balances");
    assert!(
        balances.rows.is_empty(),
        "no chart auto-upsert may fire from commit: {:?}",
        balances.rows
    );
    for table in ["projected_ledger_entries", "book_journal_lines"] {
        let rows = scoped_rows(&conn, &tenant.schema, table)
            .await
            .expect("count");
        assert!(
            rows.is_empty(),
            "{table} must stay empty on the raw commit path: {rows:?}"
        );
    }

    h.shutdown().await;
}
