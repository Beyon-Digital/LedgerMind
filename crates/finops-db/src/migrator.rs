//! The two separately invocable migrators and their target-binding entry points.
//!
//! This module is the Rust replacement for the Legacy Alembic *toolchain*, not
//! for its revisions: the revisions themselves are hand-ported in
//! [`crate::migrations`] and carry no target-selection logic. Everything that
//! Alembic's `alembic.ini` sections, `env.py`, and `-x schema=<name>` argument
//! used to decide lives here.
//!
//! | Alembic | here |
//! |---------|------|
//! | `[global_catalog]` / `[tenant_template]` config sections | [`GlobalCatalogMigrator`] / [`TenantTemplateMigrator`] |
//! | `alembic_version` table per schema | `seaql_migrations` table per schema |
//! | `env.py` `version_table_schema` + `schema_translate_map={None: s}` | one transaction-scoped `SET LOCAL search_path` |
//! | `command.upgrade(config, "head")` | `Migrator::up(&txn, None)` |
//! | `-x schema=<name>` | the `target_schema` parameter |
//!
//! # Why the target binding is a transaction, and what rides on its order
//!
//! `search_path` is a *session* setting. A pooled connection therefore cannot be
//! bound with a session-scoped `SET` without leaking that binding to whatever
//! borrows the connection next — the same hazard [`crate::tenant`] answers for
//! the data plane, and the same answer applies here: begin one transaction and
//! issue exactly one `SET LOCAL`, which reverts on commit, on rollback, and on
//! rollback-on-drop. Every statement of the upgrade — the version-table
//! bootstrap, the version reads, the ported DDL, and the version inserts — then
//! runs on that one session while the binding is active, so `seaql_migrations`
//! is created and read *in the target's own schema* and nowhere else, which is
//! what makes version tracking per-schema (Requirement 4.7).
//!
//! The step order in [`upgrade_tenant_template`] is a contract, not an
//! implementation detail (Requirement 4.8):
//!
//! 1. **validate** the schema name — before any SQL is issued, so a rejected
//!    identifier reaches no connection and opens no transaction;
//! 2. **begin** the transaction;
//! 3. `CREATE SCHEMA IF NOT EXISTS <target>` — the target must exist before it
//!    can be bound;
//! 4. `SET LOCAL search_path TO <target>, public` — the binding;
//! 5. run the migrator's `up`, which is a no-op when the target is already at
//!    head (Requirement 4.9);
//! 6. **commit** — the binding reverts and the connection returns to the pool
//!    exactly as it was borrowed.
//!
//! Identifier interpolation is safe *because* of step 1 and only because of it:
//! `SET LOCAL` and `CREATE SCHEMA` take an identifier, not a bindable parameter,
//! so the name reaches the format string solely through
//! [`assert_safe_schema_name`], the same gate the data plane uses.
//!
//! # Why `public` trails the target, and why the extension is pinned there
//!
//! `uuid-ossp` is a **database-scoped** extension whose functions live in
//! exactly one schema, and the ported revisions create it with a bare
//! `CREATE EXTENSION IF NOT EXISTS` (see the doc comment of
//! [`crate::migrations::m0001_create_tenant_template_tables`]). Two consequences
//! shape this module:
//!
//! * **`public` must trail the target on the search path.** Under a strict
//!   `SET LOCAL search_path TO <target>` the extension would land in whichever
//!   target was migrated first and the bare `IF NOT EXISTS` would then silently
//!   no-op for every later target, leaving that target's unqualified
//!   `uuid_generate_v4()` column defaults unresolvable at `CREATE TABLE` time.
//!   With `<target>, public` the target still *leads*, so every unqualified
//!   object the revisions create still lands in the target and nowhere else,
//!   while the extension's functions stay reachable.
//! * **The extension's schema must be deterministic, so it is pinned to
//!   `public`.** Trailing `public` only helps if `public` is where the extension
//!   actually is; a bare `CREATE EXTENSION` resolves to the *leading* schema,
//!   which is the target. So both entry points issue
//!   `CREATE EXTENSION IF NOT EXISTS "uuid-ossp" WITH SCHEMA public` while
//!   binding the target, which reproduces the Legacy placement exactly — the
//!   Legacy environment left `"$user", public` on the ambient search path while
//!   `schema_translate_map` steered the DDL, so its bare `CREATE EXTENSION`
//!   landed in `public` for every target. The revisions' own bare statement then
//!   no-ops harmlessly and `public.uuid_generate_v4()` resolves for the Global
//!   Catalog schema, for every pool schema, and for a silo's `public` alike.
//!
//! Pinning belongs here rather than in the revisions: the revisions are ported
//! object-for-object and are deliberately schema-agnostic, whereas *binding a
//! target* — and therefore keeping the extension's schema resolvable from that
//! target — is precisely this module's job.
//!
//! # Global Catalog
//!
//! [`upgrade_global_catalog`] runs the identical sequence against the single
//! fixed [`GLOBAL_CATALOG_SCHEMA`]. The Global Catalog revision schema-qualifies
//! every object it creates, so it does not *need* the binding for its own DDL —
//! but `seaql_migrations` is created by the migrator, unqualified, and must live
//! in `global_catalog` rather than `public` (Requirement 4.7). The binding is
//! what puts it there.

use finops_core::assert_safe_schema_name;
use sea_orm::{ConnectionTrait, DatabaseConnection, TransactionTrait};
use sea_orm_migration::{MigrationTrait, MigratorTrait, async_trait::async_trait};

use crate::{
    PersistenceError,
    migrations::{
        GLOBAL_CATALOG_SCHEMA, m0001_create_global_catalog, m0001_create_tenant_template_tables,
        m0002_enforce_events_append_only,
    },
};

/// The target schema of an enterprise silo, whose database holds one tenant.
pub const SILO_SCHEMA: &str = "public";

/// Pins the database-scoped `uuid-ossp` extension to the one schema every
/// target's search path keeps resolvable.
const PIN_UUID_OSSP_TO_PUBLIC: &str =
    r#"CREATE EXTENSION IF NOT EXISTS "uuid-ossp" WITH SCHEMA public"#;

/// The Global Catalog migration set, permanently bound to `global_catalog`.
pub struct GlobalCatalogMigrator;

#[async_trait]
impl MigratorTrait for GlobalCatalogMigrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(m0001_create_global_catalog::Migration)]
    }
}

/// The tenant-template migration set, applied into any pool schema or silo.
pub struct TenantTemplateMigrator;

#[async_trait]
impl MigratorTrait for TenantTemplateMigrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(m0001_create_tenant_template_tables::Migration),
            Box::new(m0002_enforce_events_append_only::Migration),
        ]
    }
}

/// Bring the Global Catalog schema of `conn`'s database to head.
///
/// Idempotent: a target already at head receives no schema change and the call
/// returns success (Requirement 4.9).
pub async fn upgrade_global_catalog(conn: &DatabaseConnection) -> Result<(), PersistenceError> {
    upgrade_into_schema::<GlobalCatalogMigrator>(conn, GLOBAL_CATALOG_SCHEMA).await
}

/// Bring `target_schema` of `conn`'s database to the tenant template's head.
///
/// The steps run in the mandated order — validate, begin, `CREATE SCHEMA IF NOT
/// EXISTS`, `SET LOCAL search_path`, `up`, commit — leaving
/// `seaql_migrations` resident in `target_schema` (Requirements 4.7, 4.8).
///
/// # Errors
///
/// Returns [`PersistenceError::UnsafeSchemaName`] before issuing any SQL when
/// `target_schema` fails the shared identifier gate, and
/// [`PersistenceError::Db`] when a statement is rejected, in which case the
/// whole upgrade — including the version-table writes — is rolled back.
pub async fn upgrade_tenant_template(
    conn: &DatabaseConnection,
    target_schema: &str,
) -> Result<(), PersistenceError> {
    upgrade_into_schema::<TenantTemplateMigrator>(conn, target_schema).await
}

/// The single ordered implementation both entry points share.
async fn upgrade_into_schema<M>(
    conn: &DatabaseConnection,
    target_schema: &str,
) -> Result<(), PersistenceError>
where
    M: MigratorTrait,
{
    // STEP 1 — validate before any SQL reaches any connection.
    let target = assert_safe_schema_name(target_schema)
        .map_err(|_| PersistenceError::UnsafeSchemaName(target_schema.to_owned()))?;

    // STEP 2 — one transaction carries the binding and every migration statement.
    let txn = conn.begin().await?;

    // STEP 3 — the target must exist before it can be bound.
    // The identifier reached this interpolation only through STEP 1.
    txn.execute_unprepared(&format!("CREATE SCHEMA IF NOT EXISTS {target}"))
        .await?;

    // Keep the database-scoped extension's schema deterministic and resolvable
    // from every target; see the module doc comment.
    txn.execute_unprepared(PIN_UUID_OSSP_TO_PUBLIC).await?;

    // STEP 4 — bind the target. It leads, so every unqualified object created
    // below lands in it; `public` trails only so the pinned extension resolves.
    txn.execute_unprepared(&format!("SET LOCAL search_path TO {target}, public"))
        .await?;

    // STEP 5 — bootstrap `seaql_migrations` in the bound target, apply whatever
    // is pending there, and record it. A target at head changes nothing.
    M::up(&txn, None).await?;

    // STEP 6 — commit; the binding reverts with the transaction.
    txn.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use sea_orm::{DatabaseBackend, MockDatabase};

    use super::*;

    #[test]
    fn each_migrator_declares_its_own_ported_revisions_in_order() {
        let global: Vec<String> = GlobalCatalogMigrator::migrations()
            .iter()
            .map(|migration| migration.name().to_owned())
            .collect();
        assert_eq!(global, vec![m0001_create_global_catalog::MIGRATION_NAME]);

        let template: Vec<String> = TenantTemplateMigrator::migrations()
            .iter()
            .map(|migration| migration.name().to_owned())
            .collect();
        assert_eq!(
            template,
            vec![
                m0001_create_tenant_template_tables::MIGRATION_NAME,
                m0002_enforce_events_append_only::MIGRATION_NAME,
            ],
            "the append-only revision must follow the table revision it hardens"
        );
    }

    #[tokio::test]
    async fn unsafe_target_is_rejected_before_any_statement_is_issued() {
        let unsafe_schema = "tenant_ok; DROP SCHEMA public CASCADE";
        let conn = MockDatabase::new(DatabaseBackend::Postgres).into_connection();

        let error = upgrade_tenant_template(&conn, unsafe_schema)
            .await
            .expect_err("an unsafe target must not be migrated");
        assert!(matches!(
            error,
            PersistenceError::UnsafeSchemaName(ref rejected) if rejected == unsafe_schema
        ));

        let log = conn.into_transaction_log();
        assert!(
            log.is_empty(),
            "validation must precede every statement: {log:?}"
        );
    }
}
