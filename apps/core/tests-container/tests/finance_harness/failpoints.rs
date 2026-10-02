//! Deterministic fault injection via real PostgreSQL mechanisms.
//!
//! Every hook lands on engine-enforced state — the outcome is a property of
//! the lock/protocol, not of timing:
//!
//! - [`terminate_backend`] kills a backend mid-transaction (crash
//!   failpoint): the victim's uncommitted work disappears atomically.
//! - [`set_lock_timeout_ms`] bounds a blocked lock request so a deterministic
//!   holder produces a deterministic `55P03` — the *outcome* never depends
//!   on the timeout value.
//! - [`set_deadlock_timeout_ms`] shortens deadlock detection latency for
//!   lock-order-violation probes (the cycle exists because both locks are
//!   held, not because a sleep aligned them).
//! - [`classify`] maps `DbErr` to a stable [`PgErrorKind`] so tests match on
//!   SQLSTATE classes, not message strings.

use sea_orm::{ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbErr, Statement};

/// SQLSTATE classes the harness distinguishes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PgErrorKind {
    /// `23505` unique_violation.
    UniqueViolation,
    /// `55P03` lock_not_available (lock_timeout / NOWAIT).
    LockNotAvailable,
    /// `40P01` deadlock_detected.
    DeadlockDetected,
    /// `40001` serialization_failure.
    SerializationFailure,
    /// `57P01` admin_shutdown / backend termination, or a dead connection.
    ConnectionKilled,
    /// Anything else.
    Other,
}

/// Classify a `DbErr` by SQLSTATE — SeaORM variant first, raw message
/// fallback (postgres errors embed the five-char SQLSTATE in the detail).
pub fn classify(e: &DbErr) -> PgErrorKind {
    if matches!(
        e.sql_err(),
        Some(sea_orm::SqlErr::UniqueConstraintViolation(_))
    ) {
        return PgErrorKind::UniqueViolation;
    }
    let msg = e.to_string();
    if msg.contains("55P03") || msg.contains("lock_not_available") || msg.contains("lock timeout") {
        return PgErrorKind::LockNotAvailable;
    }
    if msg.contains("40P01") || msg.contains("deadlock detected") {
        return PgErrorKind::DeadlockDetected;
    }
    if msg.contains("40001") || msg.contains("could not serialize") {
        return PgErrorKind::SerializationFailure;
    }
    if msg.contains("57P01")
        || msg.contains("terminating connection")
        || msg.contains("server closed the connection")
        || msg.contains("connection closed")
    {
        return PgErrorKind::ConnectionKilled;
    }
    PgErrorKind::Other
}

/// `pg_terminate_backend` from an admin connection — the crash failpoint.
/// Returns whether the backend was terminated (false when it already exited).
pub async fn terminate_backend(admin: &DatabaseConnection, pid: i32) -> Result<bool, DbErr> {
    let row = admin
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT pg_terminate_backend($1) AS terminated",
            [pid.into()],
        ))
        .await?
        .ok_or_else(|| DbErr::Custom("pg_terminate_backend returned no row".into()))?;
    row.try_get("", "terminated")
}

/// `SET LOCAL lock_timeout` — a blocked lock request fails deterministically
/// with `55P03` once the holder's lock outlives it.
pub async fn set_lock_timeout_ms(tx: &DatabaseTransaction, ms: u32) -> Result<(), DbErr> {
    tx.execute_unprepared(&format!("SET LOCAL lock_timeout = '{ms}ms'"))
        .await
        .map(|_| ())
}

/// `SET LOCAL deadlock_timeout` — detection latency for lock-cycle probes.
pub async fn set_deadlock_timeout_ms(tx: &DatabaseTransaction, ms: u32) -> Result<(), DbErr> {
    tx.execute_unprepared(&format!("SET LOCAL deadlock_timeout = '{ms}ms'"))
        .await
        .map(|_| ())
}
