//! Lightweight query-count/timing instrumentation.
//!
//! A task-local `(statements, db_nanos)` pair incremented by the `counted_*`
//! statement helpers; handlers open a scope via [`track`] and surface the
//! totals as response headers (`x-query-count`, `x-db-ms`). Adoption is
//! opt-in per call site — hot paths convert their `tx.query_*`/`tx.execute`
//! to the counted variants so per-route fan-out is provable with curl.
//! Outside a `track` scope the helpers still execute (the counter is a
//! no-op), so partial adoption is safe.

use std::cell::Cell;
use std::future::Future;
use std::time::Instant;

use sea_orm::{ConnectionTrait, DatabaseTransaction, DbErr, ExecResult, QueryResult, Statement};

tokio::task_local! {
    static STATS: Cell<(u64, u64)>;
}

/// Snapshot of a measured scope.
#[derive(Debug, Clone, Copy, Default)]
pub struct QueryStats {
    pub statements: u64,
    pub db_nanos: u64,
}

impl QueryStats {
    pub fn db_millis(&self) -> u64 {
        self.db_nanos / 1_000_000
    }
}

/// Run `f` inside a fresh counting scope; returns (stats, output).
pub async fn track<T, F>(f: F) -> (QueryStats, T)
where
    F: Future<Output = T>,
{
    STATS
        .scope(Cell::new((0, 0)), async {
            let out = f.await;
            let (statements, db_nanos) = STATS.with(|c| c.get());
            (
                QueryStats {
                    statements,
                    db_nanos,
                },
                out,
            )
        })
        .await
}

/// Record one statement's elapsed time. No-op outside a `track` scope.
fn record(nanos: u64) {
    let _ = STATS.try_with(|c| {
        let (n, t) = c.get();
        c.set((n + 1, t + nanos));
    });
}

/// `tx.query_all` with counting.
pub async fn query_all(
    tx: &DatabaseTransaction,
    stmt: Statement,
) -> Result<Vec<QueryResult>, DbErr> {
    let at = Instant::now();
    let out = tx.query_all(stmt).await;
    record(at.elapsed().as_nanos() as u64);
    out
}

/// `tx.query_one` with counting.
pub async fn query_one(
    tx: &DatabaseTransaction,
    stmt: Statement,
) -> Result<Option<QueryResult>, DbErr> {
    let at = Instant::now();
    let out = tx.query_one(stmt).await;
    record(at.elapsed().as_nanos() as u64);
    out
}

/// `tx.execute` with counting.
pub async fn execute(tx: &DatabaseTransaction, stmt: Statement) -> Result<ExecResult, DbErr> {
    let at = Instant::now();
    let out = tx.execute(stmt).await;
    record(at.elapsed().as_nanos() as u64);
    out
}

/// `catalog.query_one` with counting — same counter, any ConnectionTrait.
pub async fn query_one_on<C: ConnectionTrait>(
    conn: &C,
    stmt: Statement,
) -> Result<Option<QueryResult>, DbErr> {
    let at = Instant::now();
    let out = conn.query_one(stmt).await;
    record(at.elapsed().as_nanos() as u64);
    out
}
