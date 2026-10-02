//! P02 — replay/dedupe proofs on the real commit path.
//!
//! `ledger::commit`'s execution-identity dedupe makes a retried dispatch
//! return the prior committed event without appending a second effect.
//! The proofs assert the state surfaces the harness watches — events,
//! balances, receipts, outbox — stay identical across replays, and that a
//! stale-version replay without an execution identity is a clean conflict.

mod common;
mod finance_harness;

use core_lib::errors::PersistenceError;
use finance_harness::assertions::{
    assert_state_unchanged, event_count, snapshot_financial_state,
};
use finance_harness::fixtures::FinanceHarness;
use finance_harness::payloads::journal_commit;
use uuid::Uuid;

#[tokio::test]
async fn replayed_execution_id_dedupes_without_rewriting() {
    let Some(h) = FinanceHarness::boot("replay_dedupe").await else {
        return;
    };
    let tenant = h.pool_tenant("replay").await;
    let conn = h.pool_conn().await;
    let aggregate = Uuid::new_v4();
    let exec_id = Uuid::new_v4();

    let first = h
        .scoped(&tenant, |tx| {
            Box::pin(async move {
                core_lib::ledger::commit(
                    tx,
                    journal_commit("u", aggregate, 0, "1100", "2100", "50.0000", Some(exec_id)),
                )
                .await
                .map_err(|e| PersistenceError::Storage(e.to_string()))
            })
        })
        .await
        .expect("first commit");
    assert!(first.success, "{first:?}");
    assert!(!first.deduplicated, "{first:?}");
    assert_eq!(first.dynamic_version, 1, "{first:?}");

    let before = snapshot_financial_state(&conn, &tenant.schema)
        .await
        .expect("snapshot");

    // Replays: the execution identity is read BEFORE the head check, so the
    // prior event answers even when the replayed expected_version is stale
    // or arbitrary — and no second effect is ever appended.
    for expected in [0, 7] {
        let replayed = h
            .scoped(&tenant, |tx| {
                Box::pin(async move {
                    core_lib::ledger::commit(
                        tx,
                        journal_commit(
                            "u",
                            aggregate,
                            expected,
                            "1100",
                            "2100",
                            "50.0000",
                            Some(exec_id),
                        ),
                    )
                    .await
                    .map_err(|e| PersistenceError::Storage(e.to_string()))
                })
            })
            .await
            .expect("replay");
        assert!(replayed.success, "{replayed:?}");
        assert!(replayed.deduplicated, "{replayed:?}");
        assert_eq!(
            replayed.dynamic_version, 1,
            "dedupe reports the prior event's version: {replayed:?}"
        );
    }

    let after = snapshot_financial_state(&conn, &tenant.schema)
        .await
        .expect("snapshot");
    assert_state_unchanged(&before, &after);
    assert_eq!(
        event_count(&conn, &tenant.schema).await.expect("count"),
        1,
        "replays appended nothing"
    );

    h.shutdown().await;
}

/// Without an execution identity there is nothing to dedupe against: a
/// replayed commit at a stale expected_version is a version-conflict failure
/// outcome — and the stream/balances stay exactly as the first commit left
/// them.
#[tokio::test]
async fn stale_version_replay_is_a_version_conflict() {
    let Some(h) = FinanceHarness::boot("replay_stale").await else {
        return;
    };
    let tenant = h.pool_tenant("replay-stale").await;
    let conn = h.pool_conn().await;
    let aggregate = Uuid::new_v4();

    let first = h
        .scoped(&tenant, |tx| {
            Box::pin(async move {
                core_lib::ledger::commit(
                    tx,
                    journal_commit("u", aggregate, 0, "1100", "2100", "25.0000", None),
                )
                .await
                .map_err(|e| PersistenceError::Storage(e.to_string()))
            })
        })
        .await
        .expect("first commit");
    assert!(first.success, "{first:?}");

    let before = snapshot_financial_state(&conn, &tenant.schema)
        .await
        .expect("snapshot");

    let replayed = h
        .scoped(&tenant, |tx| {
            Box::pin(async move {
                core_lib::ledger::commit(
                    tx,
                    journal_commit("u", aggregate, 0, "1100", "2100", "25.0000", None),
                )
                .await
                .map_err(|e| PersistenceError::Storage(e.to_string()))
            })
        })
        .await
        .expect("replay");
    assert!(!replayed.success, "{replayed:?}");
    assert!(
        replayed.tracking_error.contains("version conflict"),
        "{replayed:?}"
    );
    assert!(!replayed.deduplicated, "{replayed:?}");

    let after = snapshot_financial_state(&conn, &tenant.schema)
        .await
        .expect("snapshot");
    assert_state_unchanged(&before, &after);
    assert_eq!(
        event_count(&conn, &tenant.schema).await.expect("count"),
        1
    );

    h.shutdown().await;
}
