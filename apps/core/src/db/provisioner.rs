//! Tenant template application — the schema-agnostic migrator driver.
//!
//! The tenant_template set is applied inside ONE explicit transaction whose
//! first statement is `SET LOCAL search_path` to the validated, SQL-safe
//! target schema. Transaction-local scoping is immune to pool round-robin
//! (the migrator opens its own transaction/savepoint internally), so every
//! unqualified object deterministically resolves into exactly one tenant's
//! schema regardless of how many connections the caller's pool holds.

use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr, TransactionTrait};
use sea_orm_migration::MigratorTrait;
use tracing::debug;

use crate::identifiers::assert_safe_schema_name;

/// Apply the `tenant_template` migration set into `schema` using `conn`.
///
/// Idempotent: the migrator applies only pending revisions and is a success
/// no-op at head (Requirement 12.4). Each target carries its own
/// `seaql_migrations` version rows inside the target schema.
pub async fn apply_tenant_template(
    conn: &DatabaseConnection,
    schema: &str,
) -> Result<(), DbErr> {
    let safe = assert_safe_schema_name(schema)
        .map_err(|e| DbErr::Custom(format!("unsafe schema name: {e}")))?;

    let tx = conn.begin().await?;
    tx.execute_unprepared(&format!("SET LOCAL search_path TO \"{safe}\", public"))
        .await?;
    tenant_template_migration::Migrator::up(&tx, None).await?;
    tx.commit().await?;
    debug!(schema = safe, "tenant template at head");
    Ok(())
}
