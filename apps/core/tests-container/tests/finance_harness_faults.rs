//! P02 — fault-injection proofs on real PostgreSQL backends.
//!
//! Every fault lands on engine-enforced semantics, not timing:
//!
//! - `pg_terminate_backend` kills a backend mid-transaction; the victim's
//!   uncommitted write disappears atomically.
//! - `lock_timeout` makes a deterministically-blocked lock request fail with
//!   `55P03` — the holder's lock is sequenced first on the same task, so the
//!   outcome can't depend on scheduling.
//! - `deadlock_timeout` + a `RaceGate` produce a guaranteed lock cycle; the
//!   engine detects it and aborts exactly one victim (`40P01`).

mod common;
mod finance_harness;

use finance_harness::assertions::{assert_unchanged, snapshot_table};
use finance_harness::barriers::RaceGate;
use finance_harness::failpoints::{
    classify, set_deadlock_timeout_ms, set_lock_timeout_ms, terminate_backend, PgErrorKind,
};
use finance_harness::fixtures::{FinanceHarness, HarnessTx};
use sea_orm::ConnectionTrait;

#[tokio::test]
async fn terminate_backend_drops_uncommitted_work() {
    let Some(h) = FinanceHarness::boot("fault_terminate").await else {
        return;
    };
    let tenant = h.pool_tenant("faults").await;
    let admin = h.pool_conn().await;

    let victim = h.begin_tx(&tenant).await;
    victim
        .exec(
            "INSERT INTO chart_of_accounts \
             (account_number, account_name, account_type) \
             VALUES ('9000', 'uncommitted', 'ASSET')",
        )
        .await
        .expect("insert in victim tx");

    let before = snapshot_table(&admin, &tenant.schema, "chart_of_accounts")
        .await
        .expect("snapshot");

    assert!(
        terminate_backend(&admin, victim.pid)
            .await
            .expect("terminate call"),
        "admin must terminate the victim backend"
    );

    let err = victim
        .commit()
        .await
        .expect_err("a killed backend cannot commit");
    assert_eq!(
        classify(&err),
        PgErrorKind::ConnectionKilled,
        "got {err}"
    );

    // The crash aborts the whole transaction — no partial effect survives.
    let after = snapshot_table(&admin, &tenant.schema, "chart_of_accounts")
        .await
        .expect("snapshot");
    assert_unchanged(&before, &after, "chart_of_accounts");

    h.shutdown().await;
}

#[tokio::test]
async fn blocked_lock_request_fails_deterministically() {
    let Some(h) = FinanceHarness::boot("fault_lock_timeout").await else {
        return;
    };
    let tenant = h.pool_tenant("locks").await;
    let admin = h.pool_conn().await;
    admin
        .execute_unprepared(&format!(
            "INSERT INTO \"{}\".chart_of_accounts \
             (account_number, account_name, account_type) \
             VALUES ('8001', 'lock target', 'ASSET')",
            tenant.schema
        ))
        .await
        .expect("target row");
    let before = snapshot_table(&admin, &tenant.schema, "chart_of_accounts")
        .await
        .expect("snapshot");

    // Sequenced on one task: the holder's lock exists before the waiter
    // requests it — deterministic contention, zero sleeps.
    let holder = h.begin_tx(&tenant).await;
    holder
        .exec("UPDATE chart_of_accounts SET account_name = 'holder' WHERE account_number = '8001'")
        .await
        .expect("holder acquires the row lock");

    let waiter = h.begin_tx(&tenant).await;
    set_lock_timeout_ms(&waiter.tx, 300)
        .await
        .expect("lock_timeout set");
    let err = waiter
        .exec("UPDATE chart_of_accounts SET account_name = 'waiter' WHERE account_number = '8001'")
        .await
        .expect_err("a deterministically blocked lock must fail");
    assert_eq!(
        classify(&err),
        PgErrorKind::LockNotAvailable,
        "expected 55P03 lock_not_available, got {err}"
    );

    holder.rollback().await.expect("holder rolls back");
    waiter.rollback().await.ok(); // waiter's tx already aborted

    let after = snapshot_table(&admin, &tenant.schema, "chart_of_accounts")
        .await
        .expect("snapshot");
    assert_unchanged(&before, &after, "chart_of_accounts");

    h.shutdown().await;
}

/// How one arm of the lock cycle resolved.
#[derive(Debug, PartialEq)]
enum ArmOutcome {
    Committed,
    Errored(PgErrorKind),
}

/// A→B and B→A lock order on two dedicated backends, released together at a
/// barrier. The cycle is structural — both first locks are held before either
/// second request fires — so the engine's deadlock detector must abort
/// exactly one arm every run.
#[tokio::test]
async fn lock_cycle_yields_one_deadlock_victim() {
    let Some(h) = FinanceHarness::boot("fault_deadlock").await else {
        return;
    };
    let tenant = h.pool_tenant("deadlock").await;
    let admin = h.pool_conn().await;
    admin
        .execute_unprepared(&format!(
            "INSERT INTO \"{}\".chart_of_accounts \
             (account_number, account_name, account_type) \
             VALUES ('8001', 'dl a', 'ASSET'), ('8002', 'dl b', 'ASSET')",
            tenant.schema
        ))
        .await
        .expect("target rows");

    // One barrier for both arms: each holds its first lock before either
    // requests the second — the cycle exists by construction.
    let gate = RaceGate::new(2);
    let run_arm = |registry: std::sync::Arc<core_lib::db::DbRegistry>,
                   schema: String,
                   gate: RaceGate,
                   first: &'static str,
                   second: &'static str| {
        tokio::spawn(async move {
            let conn = registry
                .dedicated_tenant_pool_connection()
                .await
                .expect("dedicated conn");
            let tx = HarnessTx::begin_scoped(&conn, &schema)
                .await
                .expect("scoped tx");
            set_deadlock_timeout_ms(&tx.tx, 200)
                .await
                .expect("deadlock_timeout set");
            tx.exec(&format!(
                "UPDATE chart_of_accounts SET account_name = account_name \
                 WHERE account_number = '{first}'"
            ))
            .await
            .expect("first lock");
            gate.wait().await;
            match tx
                .exec(&format!(
                    "UPDATE chart_of_accounts SET account_name = account_name \
                     WHERE account_number = '{second}'"
                ))
                .await
            {
                Ok(()) => match tx.commit().await {
                    Ok(()) => ArmOutcome::Committed,
                    Err(e) => ArmOutcome::Errored(classify(&e)),
                },
                Err(e) => ArmOutcome::Errored(classify(&e)),
            }
        })
    };

    let a = run_arm(
        h.registry.clone(),
        tenant.schema.clone(),
        gate.clone(),
        "8001",
        "8002",
    );
    let b = run_arm(h.registry.clone(), tenant.schema.clone(), gate, "8002", "8001");

    let outcomes = vec![
        a.await.expect("arm a joins"),
        b.await.expect("arm b joins"),
    ];
    let victims = outcomes
        .iter()
        .filter(|o| matches!(o, ArmOutcome::Errored(PgErrorKind::DeadlockDetected)))
        .count();
    assert_eq!(victims, 1, "exactly one deadlock victim: {outcomes:?}");
    assert!(
        outcomes.iter().any(|o| matches!(o, ArmOutcome::Committed)),
        "the surviving arm commits after the victim aborts: {outcomes:?}"
    );

    h.shutdown().await;
}
