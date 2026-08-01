//! Hand-port of Legacy Alembic revision `96fc22216c32`, "create global catalog
//! schema", the base revision of the `global_catalog` migration set.
//!
//! The port is object-for-object and order-for-order:
//!
//! 1. enable `uuid-ossp`, which powers the `uuid_generate_v4()` server defaults;
//! 2. `CREATE SCHEMA IF NOT EXISTS global_catalog` (the Legacy `env.py` issued
//!    the same statement before bootstrapping its version table, and the base
//!    revision repeated it so the revision stays self-contained);
//! 3. the `tenant_tier` and `user_role` enums, created before the tables that
//!    reference them;
//! 4. `tenants`, `users`, `tenant_assignments`, and `internal_dms` with every
//!    ported constraint (`users.email` unique, `unique_user_tenant_assignment`
//!    on `tenant_assignments(user_id, tenant_id)`, `internal_dms.channel_key`
//!    unique, and the four cascading/plain foreign keys) and both ported
//!    indexes, `idx_tenant_assignments_user` and `idx_internal_dms_channel`.
//!
//! Every object is schema-qualified to [`GLOBAL_CATALOG_SCHEMA`] because this
//! migration set is permanently bound to that one fixed schema, matching the
//! Legacy revision's explicit `schema=SCHEMA` and the schema qualification of
//! the [`crate::entities`] Global Catalog entities.
//!
//! **Nothing here supports the tenant pool's empty default `search_path`.** That
//! default is a connect-time session setting (`SET search_path TO ''`) installed
//! by the registry on tenant-pool connections in a *different* database; it is
//! not a migrated object, so this migration creates no object for it.
//!
//! `down` reverses in dependency-safe order — indexes and tables children-first,
//! then the enums — and leaves the extension and the schema in place, both being
//! environment-level objects that may be shared and are created with
//! `IF NOT EXISTS`.
//!
//! The Legacy revision created its enums with `checkfirst=True` because
//! SQLAlchemy's `ENUM.create()` is a bare DDL call. Here the once-only guarantee
//! comes from the target's `seaql_migrations` table, exactly as it came from
//! `global_catalog.alembic_version` for the rest of the Legacy revision.

use sea_orm_migration::prelude::{
    extension::postgres::{Type, TypeCreateStatement, TypeDropStatement},
    *,
};

/// The single fixed schema this migration set is permanently bound to.
pub const GLOBAL_CATALOG_SCHEMA: &str = "global_catalog";

/// The name recorded in the target schema's `seaql_migrations` table.
pub const MIGRATION_NAME: &str = "m0001_create_global_catalog";

/// Ported `tenant_tier` enum labels, in Legacy declaration order.
pub const TENANT_TIER_LABELS: [&str; 2] = ["STARTUP_POOL", "ENTERPRISE_SILO"];

/// Ported `user_role` enum labels, in Legacy declaration order.
pub const USER_ROLE_LABELS: [&str; 6] = [
    "SYSTEM_ADMIN",
    "COMPANY_OWNER",
    "FINANCE_MANAGER",
    "DATA_ENTRY",
    "EXTERNAL_AUDITOR",
    "CA_PARTNER",
];

const TENANT_TIER_TYPE: &str = "tenant_tier";
const USER_ROLE_TYPE: &str = "user_role";

const UNIQUE_USER_TENANT_ASSIGNMENT: &str = "unique_user_tenant_assignment";
const IDX_TENANT_ASSIGNMENTS_USER: &str = "idx_tenant_assignments_user";
const IDX_INTERNAL_DMS_CHANNEL: &str = "idx_internal_dms_channel";

const UUID_GENERATE_V4: &str = "uuid_generate_v4()";
const NOW: &str = "NOW()";
const STARTUP_POOL_LITERAL: &str = "'STARTUP_POOL'";
const EASTUS2_LITERAL: &str = "'eastus2'";
const TRUE_LITERAL: &str = "TRUE";

#[derive(DeriveIden)]
enum Tenants {
    Table,
    Id,
    Name,
    Tier,
    DbConnectionString,
    TargetSchemaName,
    Region,
    CreatedAt,
}

#[derive(DeriveIden)]
enum Users {
    Table,
    Id,
    Email,
    PasswordHash,
    FirstName,
    LastName,
    IsActive,
    CreatedAt,
}

#[derive(DeriveIden)]
enum TenantAssignments {
    Table,
    Id,
    UserId,
    TenantId,
    AssignedRole,
    GrantedScopes,
    CreatedAt,
}

#[derive(DeriveIden)]
enum InternalDms {
    Table,
    Id,
    ChannelKey,
    SenderId,
    RecipientId,
    EncryptedPayload,
    CreatedAt,
}

/// `CREATE EXTENSION IF NOT EXISTS "uuid-ossp"` — ported verbatim.
#[must_use]
pub fn create_uuid_ossp_extension_sql() -> String {
    r#"CREATE EXTENSION IF NOT EXISTS "uuid-ossp""#.to_owned()
}

/// `CREATE SCHEMA IF NOT EXISTS global_catalog` — ported verbatim.
#[must_use]
pub fn create_catalog_schema_sql() -> String {
    format!("CREATE SCHEMA IF NOT EXISTS {GLOBAL_CATALOG_SCHEMA}")
}

fn schema() -> Alias {
    Alias::new(GLOBAL_CATALOG_SCHEMA)
}

/// A schema-qualified reference to a Global Catalog table or enum type.
fn qualified(name: &str) -> (Alias, Alias) {
    (schema(), Alias::new(name))
}

/// The schema-qualified type name used in a column definition.
///
/// A column type is emitted verbatim rather than as a quoted identifier, so the
/// qualification is spelled out here instead of assembled from two idens.
fn enum_column_type(type_name: &str) -> Alias {
    Alias::new(format!("{GLOBAL_CATALOG_SCHEMA}.{type_name}"))
}

fn catalog_id_column<C: IntoIden>(name: C) -> ColumnDef {
    ColumnDef::new(name)
        .uuid()
        .not_null()
        .primary_key()
        .default(Expr::cust(UUID_GENERATE_V4))
        .take()
}

fn created_at_column<C: IntoIden>(name: C) -> ColumnDef {
    ColumnDef::new(name)
        .timestamp_with_time_zone()
        .not_null()
        .default(Expr::cust(NOW))
        .take()
}

fn create_enum_type(type_name: &str, labels: &[&str]) -> TypeCreateStatement {
    let mut statement = Type::create();
    statement
        .as_enum(qualified(type_name))
        .values(labels.iter().map(|label| Alias::new(*label)));
    statement
}

fn create_tenant_tier_type() -> TypeCreateStatement {
    create_enum_type(TENANT_TIER_TYPE, &TENANT_TIER_LABELS)
}

fn create_user_role_type() -> TypeCreateStatement {
    create_enum_type(USER_ROLE_TYPE, &USER_ROLE_LABELS)
}

fn create_tenants_table() -> TableCreateStatement {
    Table::create()
        .table(qualified(&Tenants::Table.to_string()))
        .col(catalog_id_column(Tenants::Id))
        .col(ColumnDef::new(Tenants::Name).string_len(255).not_null())
        .col(
            ColumnDef::new(Tenants::Tier)
                .custom(enum_column_type(TENANT_TIER_TYPE))
                .not_null()
                .default(Expr::cust(STARTUP_POOL_LITERAL)),
        )
        // Only populated for ENTERPRISE_SILO tenants; NULL for STARTUP_POOL.
        .col(ColumnDef::new(Tenants::DbConnectionString).text().null())
        .col(
            ColumnDef::new(Tenants::TargetSchemaName)
                .string_len(63)
                .not_null(),
        )
        .col(
            ColumnDef::new(Tenants::Region)
                .string_len(31)
                .not_null()
                .default(Expr::cust(EASTUS2_LITERAL)),
        )
        .col(created_at_column(Tenants::CreatedAt))
        .take()
}

fn create_users_table() -> TableCreateStatement {
    Table::create()
        .table(qualified(&Users::Table.to_string()))
        .col(catalog_id_column(Users::Id))
        .col(
            ColumnDef::new(Users::Email)
                .string_len(255)
                .not_null()
                .unique_key(),
        )
        .col(
            ColumnDef::new(Users::PasswordHash)
                .string_len(255)
                .not_null(),
        )
        .col(ColumnDef::new(Users::FirstName).string_len(100).not_null())
        .col(ColumnDef::new(Users::LastName).string_len(100).not_null())
        .col(
            ColumnDef::new(Users::IsActive)
                .boolean()
                .not_null()
                .default(Expr::cust(TRUE_LITERAL)),
        )
        .col(created_at_column(Users::CreatedAt))
        .take()
}

fn create_tenant_assignments_table() -> TableCreateStatement {
    Table::create()
        .table(qualified(&TenantAssignments::Table.to_string()))
        .col(catalog_id_column(TenantAssignments::Id))
        .col(ColumnDef::new(TenantAssignments::UserId).uuid().not_null())
        .col(
            ColumnDef::new(TenantAssignments::TenantId)
                .uuid()
                .not_null(),
        )
        .col(
            ColumnDef::new(TenantAssignments::AssignedRole)
                .custom(enum_column_type(USER_ROLE_TYPE))
                .not_null(),
        )
        .col(
            ColumnDef::new(TenantAssignments::GrantedScopes)
                .array(ColumnType::Text)
                .not_null(),
        )
        .col(created_at_column(TenantAssignments::CreatedAt))
        .index(
            Index::create()
                .name(UNIQUE_USER_TENANT_ASSIGNMENT)
                .col(TenantAssignments::UserId)
                .col(TenantAssignments::TenantId)
                .unique(),
        )
        .foreign_key(
            ForeignKey::create()
                .from_col(TenantAssignments::UserId)
                .to(qualified(&Users::Table.to_string()), Users::Id)
                .on_delete(ForeignKeyAction::Cascade),
        )
        .foreign_key(
            ForeignKey::create()
                .from_col(TenantAssignments::TenantId)
                .to(qualified(&Tenants::Table.to_string()), Tenants::Id)
                .on_delete(ForeignKeyAction::Cascade),
        )
        .take()
}

fn create_internal_dms_table() -> TableCreateStatement {
    Table::create()
        .table(qualified(&InternalDms::Table.to_string()))
        .col(catalog_id_column(InternalDms::Id))
        .col(
            ColumnDef::new(InternalDms::ChannelKey)
                .string_len(255)
                .not_null()
                .unique_key(),
        )
        .col(ColumnDef::new(InternalDms::SenderId).uuid().not_null())
        .col(ColumnDef::new(InternalDms::RecipientId).uuid().not_null())
        .col(
            ColumnDef::new(InternalDms::EncryptedPayload)
                .text()
                .not_null(),
        )
        .col(created_at_column(InternalDms::CreatedAt))
        .foreign_key(
            ForeignKey::create()
                .from_col(InternalDms::SenderId)
                .to(qualified(&Users::Table.to_string()), Users::Id),
        )
        .foreign_key(
            ForeignKey::create()
                .from_col(InternalDms::RecipientId)
                .to(qualified(&Users::Table.to_string()), Users::Id),
        )
        .take()
}

fn create_tenant_assignments_user_index() -> IndexCreateStatement {
    Index::create()
        .name(IDX_TENANT_ASSIGNMENTS_USER)
        .table(qualified(&TenantAssignments::Table.to_string()))
        .col(TenantAssignments::UserId)
        .take()
}

fn create_internal_dms_channel_index() -> IndexCreateStatement {
    Index::create()
        .name(IDX_INTERNAL_DMS_CHANNEL)
        .table(qualified(&InternalDms::Table.to_string()))
        .col(InternalDms::ChannelKey)
        .take()
}

fn drop_catalog_index(index_name: &str, table_name: &str) -> IndexDropStatement {
    let mut statement = Index::drop();
    statement.name(index_name).table(qualified(table_name));
    statement
}

fn drop_tenant_assignments_user_index() -> IndexDropStatement {
    drop_catalog_index(
        IDX_TENANT_ASSIGNMENTS_USER,
        &TenantAssignments::Table.to_string(),
    )
}

fn drop_internal_dms_channel_index() -> IndexDropStatement {
    drop_catalog_index(IDX_INTERNAL_DMS_CHANNEL, &InternalDms::Table.to_string())
}

fn drop_catalog_table(name: &str) -> TableDropStatement {
    Table::drop().table(qualified(name)).take()
}

fn drop_catalog_type(name: &str) -> TypeDropStatement {
    let mut statement = Type::drop();
    statement.name(qualified(name));
    statement
}

/// The Global Catalog base migration.
#[derive(Copy, Clone, Debug, Default)]
pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        MIGRATION_NAME
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // 1. uuid-ossp powers the uuid_generate_v4() server defaults below.
        manager
            .get_connection()
            .execute_unprepared(&create_uuid_ossp_extension_sql())
            .await?;

        // 2. The fixed catalog schema (also where seaql_migrations lives).
        manager
            .get_connection()
            .execute_unprepared(&create_catalog_schema_sql())
            .await?;

        // 3. Enum types — created before the tables that reference them.
        manager.create_type(create_tenant_tier_type()).await?;
        manager.create_type(create_user_role_type()).await?;

        // 4. Tables, parents before children, each index directly after its table.
        manager.create_table(create_tenants_table()).await?;
        manager.create_table(create_users_table()).await?;
        manager
            .create_table(create_tenant_assignments_table())
            .await?;
        manager
            .create_index(create_tenant_assignments_user_index())
            .await?;
        manager.create_table(create_internal_dms_table()).await?;
        manager
            .create_index(create_internal_dms_channel_index())
            .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_index(drop_internal_dms_channel_index())
            .await?;
        manager
            .drop_table(drop_catalog_table(&InternalDms::Table.to_string()))
            .await?;

        manager
            .drop_index(drop_tenant_assignments_user_index())
            .await?;
        manager
            .drop_table(drop_catalog_table(&TenantAssignments::Table.to_string()))
            .await?;

        manager
            .drop_table(drop_catalog_table(&Users::Table.to_string()))
            .await?;
        manager
            .drop_table(drop_catalog_table(&Tenants::Table.to_string()))
            .await?;

        manager.drop_type(drop_catalog_type(USER_ROLE_TYPE)).await?;
        manager
            .drop_type(drop_catalog_type(TENANT_TIER_TYPE))
            .await?;

        Ok(())
    }
}

/// The ordered PostgreSQL statements [`Migration::up`] applies.
///
/// Exposed for structural assertions: the statement list is the migration's
/// entire observable effect, so tests can hold the port to the Legacy revision
/// without a live PostgreSQL server.
#[must_use]
pub fn up_statements() -> Vec<String> {
    vec![
        create_uuid_ossp_extension_sql(),
        create_catalog_schema_sql(),
        create_tenant_tier_type().build_ref(&PostgresQueryBuilder),
        create_user_role_type().build_ref(&PostgresQueryBuilder),
        render_schema(&create_tenants_table()),
        render_schema(&create_users_table()),
        render_schema(&create_tenant_assignments_table()),
        render_schema(&create_tenant_assignments_user_index()),
        render_schema(&create_internal_dms_table()),
        render_schema(&create_internal_dms_channel_index()),
    ]
}

/// The ordered PostgreSQL statements [`Migration::down`] applies.
#[must_use]
pub fn down_statements() -> Vec<String> {
    vec![
        render_schema(&drop_internal_dms_channel_index()),
        render_schema(&drop_catalog_table(&InternalDms::Table.to_string())),
        render_schema(&drop_tenant_assignments_user_index()),
        render_schema(&drop_catalog_table(&TenantAssignments::Table.to_string())),
        render_schema(&drop_catalog_table(&Users::Table.to_string())),
        render_schema(&drop_catalog_table(&Tenants::Table.to_string())),
        drop_catalog_type(USER_ROLE_TYPE).build_ref(&PostgresQueryBuilder),
        drop_catalog_type(TENANT_TIER_TYPE).build_ref(&PostgresQueryBuilder),
    ]
}

fn render_schema<S: SchemaStatementBuilder>(statement: &S) -> String {
    statement.build(PostgresQueryBuilder)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every statement of the ported revision, verbatim and in order.
    const EXPECTED_UP: [&str; 10] = [
        r#"CREATE EXTENSION IF NOT EXISTS "uuid-ossp""#,
        "CREATE SCHEMA IF NOT EXISTS global_catalog",
        r#"CREATE TYPE "global_catalog"."tenant_tier" AS ENUM ('STARTUP_POOL', 'ENTERPRISE_SILO')"#,
        r#"CREATE TYPE "global_catalog"."user_role" AS ENUM ('SYSTEM_ADMIN', 'COMPANY_OWNER', 'FINANCE_MANAGER', 'DATA_ENTRY', 'EXTERNAL_AUDITOR', 'CA_PARTNER')"#,
        r#"CREATE TABLE "global_catalog"."tenants" ( "id" uuid NOT NULL PRIMARY KEY DEFAULT uuid_generate_v4(), "name" varchar(255) NOT NULL, "tier" global_catalog.tenant_tier NOT NULL DEFAULT 'STARTUP_POOL', "db_connection_string" text NULL, "target_schema_name" varchar(63) NOT NULL, "region" varchar(31) NOT NULL DEFAULT 'eastus2', "created_at" timestamp with time zone NOT NULL DEFAULT NOW() )"#,
        r#"CREATE TABLE "global_catalog"."users" ( "id" uuid NOT NULL PRIMARY KEY DEFAULT uuid_generate_v4(), "email" varchar(255) NOT NULL UNIQUE, "password_hash" varchar(255) NOT NULL, "first_name" varchar(100) NOT NULL, "last_name" varchar(100) NOT NULL, "is_active" bool NOT NULL DEFAULT TRUE, "created_at" timestamp with time zone NOT NULL DEFAULT NOW() )"#,
        r#"CREATE TABLE "global_catalog"."tenant_assignments" ( "id" uuid NOT NULL PRIMARY KEY DEFAULT uuid_generate_v4(), "user_id" uuid NOT NULL, "tenant_id" uuid NOT NULL, "assigned_role" global_catalog.user_role NOT NULL, "granted_scopes" text[] NOT NULL, "created_at" timestamp with time zone NOT NULL DEFAULT NOW(), CONSTRAINT "unique_user_tenant_assignment" UNIQUE ("user_id", "tenant_id"), FOREIGN KEY ("user_id") REFERENCES "global_catalog"."users" ("id") ON DELETE CASCADE, FOREIGN KEY ("tenant_id") REFERENCES "global_catalog"."tenants" ("id") ON DELETE CASCADE )"#,
        r#"CREATE INDEX "idx_tenant_assignments_user" ON "global_catalog"."tenant_assignments" ("user_id")"#,
        r#"CREATE TABLE "global_catalog"."internal_dms" ( "id" uuid NOT NULL PRIMARY KEY DEFAULT uuid_generate_v4(), "channel_key" varchar(255) NOT NULL UNIQUE, "sender_id" uuid NOT NULL, "recipient_id" uuid NOT NULL, "encrypted_payload" text NOT NULL, "created_at" timestamp with time zone NOT NULL DEFAULT NOW(), FOREIGN KEY ("sender_id") REFERENCES "global_catalog"."users" ("id"), FOREIGN KEY ("recipient_id") REFERENCES "global_catalog"."users" ("id") )"#,
        r#"CREATE INDEX "idx_internal_dms_channel" ON "global_catalog"."internal_dms" ("channel_key")"#,
    ];

    const EXPECTED_DOWN: [&str; 8] = [
        r#"DROP INDEX "global_catalog"."idx_internal_dms_channel""#,
        r#"DROP TABLE "global_catalog"."internal_dms""#,
        r#"DROP INDEX "global_catalog"."idx_tenant_assignments_user""#,
        r#"DROP TABLE "global_catalog"."tenant_assignments""#,
        r#"DROP TABLE "global_catalog"."users""#,
        r#"DROP TABLE "global_catalog"."tenants""#,
        r#"DROP TYPE "global_catalog"."user_role""#,
        r#"DROP TYPE "global_catalog"."tenant_tier""#,
    ];

    #[test]
    fn migration_name_is_the_ported_revision_slug() {
        assert_eq!(Migration.name(), "m0001_create_global_catalog");
        assert_eq!(Migration.name(), MIGRATION_NAME);
    }

    #[test]
    fn up_ports_every_statement_of_the_legacy_revision_in_order() {
        assert_eq!(up_statements(), EXPECTED_UP);
    }

    #[test]
    fn down_reverses_in_dependency_safe_order_and_keeps_extension_and_schema() {
        assert_eq!(down_statements(), EXPECTED_DOWN);

        let down = down_statements().join("\n");
        assert!(!down.contains("DROP EXTENSION"), "{down}");
        assert!(!down.contains("DROP SCHEMA"), "{down}");
    }

    #[test]
    fn every_created_object_is_qualified_to_the_catalog_schema() {
        // The two environment-level statements are unqualified by definition:
        // one names an extension, the other creates the schema itself.
        for statement in up_statements().into_iter().skip(2) {
            assert!(
                statement.contains(r#""global_catalog"."#),
                "unqualified catalog object: {statement}"
            );
        }
        for statement in down_statements() {
            assert!(
                statement.contains(r#""global_catalog"."#),
                "unqualified catalog object: {statement}"
            );
        }
    }

    #[test]
    fn enum_labels_match_the_legacy_declaration_order() {
        assert_eq!(TENANT_TIER_LABELS, ["STARTUP_POOL", "ENTERPRISE_SILO"]);
        assert_eq!(
            USER_ROLE_LABELS,
            [
                "SYSTEM_ADMIN",
                "COMPANY_OWNER",
                "FINANCE_MANAGER",
                "DATA_ENTRY",
                "EXTERNAL_AUDITOR",
                "CA_PARTNER",
            ]
        );
    }

    #[test]
    fn enums_are_created_before_the_tables_that_reference_them() {
        let statements = up_statements();
        let tenant_tier_type = statements
            .iter()
            .position(|statement| {
                statement.contains(r#"CREATE TYPE "global_catalog"."tenant_tier""#)
            })
            .expect("the tenant_tier type must be created");
        let user_role_type = statements
            .iter()
            .position(|statement| statement.contains(r#"CREATE TYPE "global_catalog"."user_role""#))
            .expect("the user_role type must be created");
        let tenants_table = statements
            .iter()
            .position(|statement| statement.contains(r#"CREATE TABLE "global_catalog"."tenants""#))
            .expect("the tenants table must be created");
        let assignments_table = statements
            .iter()
            .position(|statement| {
                statement.contains(r#"CREATE TABLE "global_catalog"."tenant_assignments""#)
            })
            .expect("the tenant_assignments table must be created");

        assert!(tenant_tier_type < tenants_table);
        assert!(user_role_type < assignments_table);
    }

    #[test]
    fn foreign_keys_precede_their_referencing_tables() {
        let statements = up_statements();
        let users_table = statements
            .iter()
            .position(|statement| statement.contains(r#"CREATE TABLE "global_catalog"."users""#))
            .expect("the users table must be created");
        let assignments_table = statements
            .iter()
            .position(|statement| {
                statement.contains(r#"CREATE TABLE "global_catalog"."tenant_assignments""#)
            })
            .expect("the tenant_assignments table must be created");
        let internal_dms_table = statements
            .iter()
            .position(|statement| {
                statement.contains(r#"CREATE TABLE "global_catalog"."internal_dms""#)
            })
            .expect("the internal_dms table must be created");

        assert!(users_table < assignments_table);
        assert!(users_table < internal_dms_table);
    }

    /// Requirement 4.14: the empty pool `search_path` is a connect-time session
    /// setting installed on tenant-pool connections in a *different* database.
    /// This migration must create nothing on its behalf.
    #[test]
    fn no_statement_creates_an_object_supporting_the_empty_search_path() {
        for statement in up_statements().into_iter().chain(down_statements()) {
            let lowered = statement.to_lowercase();
            assert!(
                !lowered.contains("search_path"),
                "the Global Catalog migration must create no search_path object: {statement}"
            );
            for forbidden in ["set ", "alter role", "alter database", "create role"] {
                assert!(
                    !lowered.contains(forbidden),
                    "unexpected session/role statement in the catalog migration: {statement}"
                );
            }
        }
    }

    #[test]
    fn only_the_ported_objects_are_created() {
        let up = up_statements();
        let created_tables: Vec<&String> = up
            .iter()
            .filter(|statement| statement.starts_with("CREATE TABLE"))
            .collect();
        let created_types: Vec<&String> = up
            .iter()
            .filter(|statement| statement.starts_with("CREATE TYPE"))
            .collect();
        let created_indexes: Vec<&String> = up
            .iter()
            .filter(|statement| statement.starts_with("CREATE INDEX"))
            .collect();

        assert_eq!(created_tables.len(), 4);
        assert_eq!(created_types.len(), 2);
        assert_eq!(created_indexes.len(), 2);
        assert_eq!(up.len(), 10, "no statement beyond the ported revision");
    }
}
