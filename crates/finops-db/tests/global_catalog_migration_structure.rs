//! Structural assertions for the hand-ported Global Catalog migration.
//!
//! This is the Rust counterpart of the Legacy `test_global_catalog_structure_example.py`.
//! It applies [`m0001_create_global_catalog`] into a real, empty PostgreSQL and
//! then introspects `information_schema` and `pg_catalog` for the specific
//! objects, types, defaults, constraints, and indexes the ported Alembic
//! revision materialized. It is an example (structural) test: one concrete
//! fully-applied schema is inspected, complementing the DB-backed property
//! tests that exercise behaviour.
//!
//! It also asserts the negative half of Requirement 4.14 — the migration creates
//! **no** object supporting the tenant pool's empty default `search_path` — and
//! that the four Global Catalog SeaORM entities read back rows written by raw
//! SQL against the migrated schema, so entity definitions and migrated DDL
//! cannot drift apart.
//!
//! Toolchain resilience: when neither `FINOPS_DB_MIGRATION_TEST_URL` nor a usable
//! testcontainers runtime is available the test reports the skip and returns,
//! mirroring the crate's existing DB-backed properties P1 and P2.
//!
//! **Validates: Requirements 4.14**

use std::{collections::BTreeSet, env};

use finops_db::{
    entities::{internal_dm, tenant, tenant_assignment, user},
    migrations::m0001_create_global_catalog::{
        GLOBAL_CATALOG_SCHEMA, Migration, TENANT_TIER_LABELS, USER_ROLE_LABELS,
    },
};
use sea_orm::{Database, DatabaseConnection, EntityTrait, prelude::Uuid};
use sea_orm_migration::{MigrationTrait, SchemaManager};
use sqlx::{PgPool, Row, postgres::PgPoolOptions};
use testcontainers::{
    ContainerAsync, GenericImage, ImageExt,
    core::{IntoContainerPort, WaitFor},
    runners::AsyncRunner,
};

const TEST_DATABASE_URL_ENV: &str = "FINOPS_DB_MIGRATION_TEST_URL";
const POSTGRES_PORT: u16 = 5432;

const CATALOG_TABLES: [&str; 4] = ["tenants", "users", "tenant_assignments", "internal_dms"];

struct PostgresHarness {
    url: String,
    _container: Option<ContainerAsync<GenericImage>>,
}

impl PostgresHarness {
    async fn start() -> Result<Self, String> {
        if let Ok(url) = env::var(TEST_DATABASE_URL_ENV)
            && !url.trim().is_empty()
        {
            return Ok(Self {
                url,
                _container: None,
            });
        }

        let container = GenericImage::new("postgres", "16-alpine")
            .with_exposed_port(POSTGRES_PORT.tcp())
            .with_wait_for(WaitFor::message_on_stderr(
                "database system is ready to accept connections",
            ))
            .with_env_var("POSTGRES_USER", "postgres")
            .with_env_var("POSTGRES_PASSWORD", "postgres")
            .with_env_var("POSTGRES_DB", "postgres")
            .start()
            .await
            .map_err(|error| format!("testcontainers could not start PostgreSQL: {error}"))?;
        let host = container
            .get_host()
            .await
            .map_err(|error| format!("could not resolve PostgreSQL container host: {error}"))?;
        let port = container
            .get_host_port_ipv4(POSTGRES_PORT)
            .await
            .map_err(|error| format!("could not resolve PostgreSQL container port: {error}"))?;

        Ok(Self {
            url: format!("postgresql://postgres:postgres@{host}:{port}/postgres"),
            _container: Some(container),
        })
    }
}

async fn enum_labels(pool: &PgPool, type_name: &str) -> Vec<String> {
    sqlx::query(
        "SELECT e.enumlabel::text AS label \
         FROM pg_type t \
         JOIN pg_enum e ON e.enumtypid = t.oid \
         JOIN pg_namespace n ON n.oid = t.typnamespace \
         WHERE t.typname = $1 AND n.nspname = $2 \
         ORDER BY e.enumsortorder",
    )
    .bind(type_name)
    .bind(GLOBAL_CATALOG_SCHEMA)
    .fetch_all(pool)
    .await
    .expect("enum labels should be readable")
    .into_iter()
    .map(|row| row.get::<String, _>("label"))
    .collect()
}

/// `(is_nullable, data_type, udt_name, column_default)` for one migrated column.
async fn column(
    pool: &PgPool,
    table: &str,
    column: &str,
) -> (String, String, String, Option<String>) {
    let row = sqlx::query(
        "SELECT is_nullable, data_type, udt_name, column_default \
         FROM information_schema.columns \
         WHERE table_schema = $1 AND table_name = $2 AND column_name = $3",
    )
    .bind(GLOBAL_CATALOG_SCHEMA)
    .bind(table)
    .bind(column)
    .fetch_optional(pool)
    .await
    .expect("information_schema should be readable")
    .unwrap_or_else(|| panic!("migrated column {table}.{column} is missing"));

    (
        row.get("is_nullable"),
        row.get("data_type"),
        row.get("udt_name"),
        row.get("column_default"),
    )
}

async fn scalars(pool: &PgPool, sql: &str, bind: &str) -> BTreeSet<String> {
    sqlx::query(sql)
        .bind(bind)
        .fetch_all(pool)
        .await
        .expect("catalog introspection should succeed")
        .into_iter()
        .map(|row| row.get::<String, _>(0))
        .collect()
}

async fn assert_extension_and_enums(pool: &PgPool) {
    let extension = sqlx::query("SELECT 1 FROM pg_extension WHERE extname = 'uuid-ossp'")
        .fetch_optional(pool)
        .await
        .expect("pg_extension should be readable");
    assert!(
        extension.is_some(),
        "the migration must enable uuid-ossp for the uuid_generate_v4() defaults"
    );

    assert_eq!(
        enum_labels(pool, "tenant_tier").await,
        TENANT_TIER_LABELS,
        "tenant_tier labels and their order must match the ported revision"
    );
    assert_eq!(
        enum_labels(pool, "user_role").await,
        USER_ROLE_LABELS,
        "user_role labels and their order must match the ported revision"
    );
}

async fn assert_tenants_shape(pool: &PgPool) {
    let (nullable, data_type, udt, default) = column(pool, "tenants", "id").await;
    assert_eq!(nullable, "NO");
    assert_eq!(udt, "uuid");
    assert_eq!(data_type, "uuid");
    assert!(
        default
            .as_deref()
            .unwrap_or_default()
            .contains("uuid_generate_v4"),
        "tenants.id must default to uuid_generate_v4(): {default:?}"
    );

    let (nullable, data_type, udt, default) = column(pool, "tenants", "tier").await;
    assert_eq!(nullable, "NO");
    assert_eq!(data_type, "USER-DEFINED");
    assert_eq!(udt, "tenant_tier");
    assert!(
        default
            .as_deref()
            .unwrap_or_default()
            .contains("STARTUP_POOL"),
        "tenants.tier must default to STARTUP_POOL: {default:?}"
    );

    let (nullable, _, _, _) = column(pool, "tenants", "db_connection_string").await;
    assert_eq!(
        nullable, "YES",
        "only ENTERPRISE_SILO tenants populate db_connection_string"
    );

    let (nullable, _, _, _) = column(pool, "tenants", "target_schema_name").await;
    assert_eq!(nullable, "NO");

    let (nullable, _, _, default) = column(pool, "tenants", "region").await;
    assert_eq!(nullable, "NO");
    assert!(
        default.as_deref().unwrap_or_default().contains("eastus2"),
        "tenants.region must default to eastus2: {default:?}"
    );

    let (nullable, data_type, _, default) = column(pool, "tenants", "created_at").await;
    assert_eq!(nullable, "NO");
    assert_eq!(data_type, "timestamp with time zone");
    assert!(
        default.is_some(),
        "tenants.created_at must default to NOW()"
    );

    for (name, length) in [
        ("name", 255_i32),
        ("target_schema_name", 63),
        ("region", 31),
    ] {
        let width: i32 = sqlx::query(
            "SELECT character_maximum_length FROM information_schema.columns \
             WHERE table_schema = $1 AND table_name = 'tenants' AND column_name = $2",
        )
        .bind(GLOBAL_CATALOG_SCHEMA)
        .bind(name)
        .fetch_one(pool)
        .await
        .expect("column width should be readable")
        .get("character_maximum_length");
        assert_eq!(width, length, "tenants.{name} width");
    }
}

async fn assert_users_shape(pool: &PgPool) {
    let (nullable, _, _, default) = column(pool, "users", "is_active").await;
    assert_eq!(nullable, "NO");
    assert!(
        default.as_deref().unwrap_or_default().contains("true"),
        "users.is_active must default to TRUE: {default:?}"
    );

    let unique_columns = scalars(
        pool,
        "SELECT kcu.column_name FROM information_schema.table_constraints tc \
         JOIN information_schema.key_column_usage kcu \
           ON tc.constraint_name = kcu.constraint_name \
          AND tc.constraint_schema = kcu.constraint_schema \
         WHERE tc.table_schema = $1 AND tc.table_name = 'users' \
           AND tc.constraint_type = 'UNIQUE'",
        GLOBAL_CATALOG_SCHEMA,
    )
    .await;
    assert_eq!(
        unique_columns,
        BTreeSet::from(["email".to_owned()]),
        "users.email must carry the ported UNIQUE constraint"
    );
}

async fn assert_tenant_assignments_shape(pool: &PgPool) {
    let (_, data_type, udt, _) = column(pool, "tenant_assignments", "assigned_role").await;
    assert_eq!(data_type, "USER-DEFINED");
    assert_eq!(udt, "user_role");

    let (nullable, data_type, udt, _) = column(pool, "tenant_assignments", "granted_scopes").await;
    assert_eq!(nullable, "NO");
    assert_eq!(data_type, "ARRAY");
    assert_eq!(udt, "_text", "granted_scopes must be TEXT[]");

    let pair = scalars(
        pool,
        "SELECT kcu.column_name FROM information_schema.table_constraints tc \
         JOIN information_schema.key_column_usage kcu \
           ON tc.constraint_name = kcu.constraint_name \
          AND tc.constraint_schema = kcu.constraint_schema \
         WHERE tc.table_schema = $1 AND tc.table_name = 'tenant_assignments' \
           AND tc.constraint_type = 'UNIQUE' \
           AND tc.constraint_name = 'unique_user_tenant_assignment'",
        GLOBAL_CATALOG_SCHEMA,
    )
    .await;
    assert_eq!(
        pair,
        BTreeSet::from(["tenant_id".to_owned(), "user_id".to_owned()]),
        "unique_user_tenant_assignment must cover exactly (user_id, tenant_id)"
    );
}

async fn assert_internal_dms_shape(pool: &PgPool) {
    let unique_columns = scalars(
        pool,
        "SELECT kcu.column_name FROM information_schema.table_constraints tc \
         JOIN information_schema.key_column_usage kcu \
           ON tc.constraint_name = kcu.constraint_name \
          AND tc.constraint_schema = kcu.constraint_schema \
         WHERE tc.table_schema = $1 AND tc.table_name = 'internal_dms' \
           AND tc.constraint_type = 'UNIQUE'",
        GLOBAL_CATALOG_SCHEMA,
    )
    .await;
    assert_eq!(
        unique_columns,
        BTreeSet::from(["channel_key".to_owned()]),
        "internal_dms.channel_key must carry the ported UNIQUE constraint"
    );

    let (nullable, data_type, _, _) = column(pool, "internal_dms", "encrypted_payload").await;
    assert_eq!(nullable, "NO");
    assert_eq!(data_type, "text");
}

async fn assert_foreign_key_actions(pool: &PgPool) {
    let rows = sqlx::query(
        "SELECT c.conrelid::regclass::text AS child, a.attname::text AS column_name, \
                c.confdeltype::text AS on_delete \
         FROM pg_constraint c \
         JOIN pg_namespace n ON n.oid = c.connamespace \
         JOIN unnest(c.conkey) AS k(attnum) ON true \
         JOIN pg_attribute a ON a.attrelid = c.conrelid AND a.attnum = k.attnum \
         WHERE n.nspname = $1 AND c.contype = 'f'",
    )
    .bind(GLOBAL_CATALOG_SCHEMA)
    .fetch_all(pool)
    .await
    .expect("pg_constraint should be readable");

    let mut actions: Vec<(String, String)> = rows
        .into_iter()
        .map(|row| {
            (
                format!(
                    "{}.{}",
                    row.get::<String, _>("child"),
                    row.get::<String, _>("column_name")
                ),
                row.get::<String, _>("on_delete"),
            )
        })
        .collect();
    actions.sort();

    // 'c' = CASCADE, 'a' = NO ACTION.
    assert_eq!(
        actions,
        vec![
            (
                "global_catalog.internal_dms.recipient_id".to_owned(),
                "a".to_owned()
            ),
            (
                "global_catalog.internal_dms.sender_id".to_owned(),
                "a".to_owned()
            ),
            (
                "global_catalog.tenant_assignments.tenant_id".to_owned(),
                "c".to_owned()
            ),
            (
                "global_catalog.tenant_assignments.user_id".to_owned(),
                "c".to_owned()
            ),
        ],
        "the four ported foreign keys and their ON DELETE actions must match"
    );
}

async fn assert_indexes(pool: &PgPool) {
    let indexes = scalars(
        pool,
        "SELECT indexname FROM pg_indexes WHERE schemaname = $1",
        GLOBAL_CATALOG_SCHEMA,
    )
    .await;
    assert!(
        indexes.contains("idx_tenant_assignments_user"),
        "{indexes:?}"
    );
    assert!(indexes.contains("idx_internal_dms_channel"), "{indexes:?}");
}

/// Requirement 4.14: the migration creates no object on behalf of the empty
/// default `search_path`, that default being a connect-time session setting
/// installed on the tenant pool's connections in a different database.
async fn assert_no_empty_search_path_object(pool: &PgPool) {
    let tables = scalars(
        pool,
        "SELECT table_name FROM information_schema.tables WHERE table_schema = $1",
        GLOBAL_CATALOG_SCHEMA,
    )
    .await;
    assert_eq!(
        tables,
        CATALOG_TABLES
            .iter()
            .map(|table| (*table).to_owned())
            .collect::<BTreeSet<String>>(),
        "the catalog schema must hold exactly the four ported tables"
    );

    let routines = scalars(
        pool,
        "SELECT p.proname::text FROM pg_proc p \
         JOIN pg_namespace n ON n.oid = p.pronamespace WHERE n.nspname = $1",
        GLOBAL_CATALOG_SCHEMA,
    )
    .await;
    assert!(
        routines.is_empty(),
        "the catalog migration must create no routine: {routines:?}"
    );

    let settings: Vec<String> =
        sqlx::query("SELECT unnest(setconfig)::text AS setting FROM pg_db_role_setting")
            .fetch_all(pool)
            .await
            .expect("pg_db_role_setting should be readable")
            .into_iter()
            .map(|row| row.get::<String, _>("setting"))
            .collect();
    assert!(
        settings
            .iter()
            .all(|setting| !setting.contains("search_path")),
        "the catalog migration must install no persistent search_path setting: {settings:?}"
    );

    let event_triggers: i64 = sqlx::query("SELECT count(*) AS total FROM pg_event_trigger")
        .fetch_one(pool)
        .await
        .expect("pg_event_trigger should be readable")
        .get("total");
    assert_eq!(event_triggers, 0);
}

/// The migrated DDL and the SeaORM Global Catalog entities must agree.
async fn assert_entities_read_the_migrated_schema(pool: &PgPool, conn: &DatabaseConnection) {
    let user_id = Uuid::from_u128(0x0101);
    let recipient_id = Uuid::from_u128(0x0102);
    let tenant_id = Uuid::from_u128(0x0201);

    for (id, email) in [
        (user_id, "owner@example.test"),
        (recipient_id, "auditor@example.test"),
    ] {
        sqlx::query(
            "INSERT INTO global_catalog.users \
             (id, email, password_hash, first_name, last_name) \
             VALUES ($1::uuid, $2, 'hash', 'First', 'Last')",
        )
        .bind(id.to_string())
        .bind(email)
        .execute(pool)
        .await
        .expect("the migrated users table should accept the ported column set");
    }

    sqlx::query(
        "INSERT INTO global_catalog.tenants (id, name, target_schema_name) \
         VALUES ($1::uuid, 'Structural tenant', 'tenant_structural')",
    )
    .bind(tenant_id.to_string())
    .execute(pool)
    .await
    .expect("the migrated tenants table should accept the ported column set");

    sqlx::query(
        "INSERT INTO global_catalog.tenant_assignments \
         (user_id, tenant_id, assigned_role, granted_scopes) \
         VALUES ($1::uuid, $2::uuid, 'FINANCE_MANAGER', ARRAY['ledger:read','ledger:write'])",
    )
    .bind(user_id.to_string())
    .bind(tenant_id.to_string())
    .execute(pool)
    .await
    .expect("the migrated tenant_assignments table should accept the ported column set");

    sqlx::query(
        "INSERT INTO global_catalog.internal_dms \
         (channel_key, sender_id, recipient_id, encrypted_payload) \
         VALUES ('channel-1', $1::uuid, $2::uuid, 'ciphertext')",
    )
    .bind(user_id.to_string())
    .bind(recipient_id.to_string())
    .execute(pool)
    .await
    .expect("the migrated internal_dms table should accept the ported column set");

    let stored_tenant = tenant::Entity::find_by_id(tenant_id)
        .one(conn)
        .await
        .expect("the tenant entity must map the migrated tenants table")
        .expect("the seeded tenant row must be readable");
    assert_eq!(stored_tenant.tier, tenant::TenantTier::StartupPool);
    assert_eq!(stored_tenant.region, "eastus2");
    assert_eq!(stored_tenant.db_connection_string, None);
    assert_eq!(stored_tenant.target_schema_name, "tenant_structural");

    let stored_user = user::Entity::find_by_id(user_id)
        .one(conn)
        .await
        .expect("the user entity must map the migrated users table")
        .expect("the seeded user row must be readable");
    assert_eq!(stored_user.email, "owner@example.test");
    assert!(stored_user.is_active);

    let assignments = tenant_assignment::Entity::find()
        .all(conn)
        .await
        .expect("the assignment entity must map the migrated tenant_assignments table");
    assert_eq!(assignments.len(), 1);
    assert_eq!(assignments[0].assigned_role, user::UserRole::FinanceManager);
    assert_eq!(
        assignments[0].granted_scopes,
        vec!["ledger:read".to_owned(), "ledger:write".to_owned()]
    );

    let messages = internal_dm::Entity::find()
        .all(conn)
        .await
        .expect("the DM entity must map the migrated internal_dms table");
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].channel_key, "channel-1");
    assert_eq!(messages[0].sender_id, user_id);
    assert_eq!(messages[0].recipient_id, recipient_id);
}

async fn assert_down_reverses_the_migration(pool: &PgPool, conn: &DatabaseConnection) {
    Migration
        .down(&SchemaManager::new(conn))
        .await
        .expect("down should reverse the Global Catalog migration");

    let tables = scalars(
        pool,
        "SELECT table_name FROM information_schema.tables WHERE table_schema = $1",
        GLOBAL_CATALOG_SCHEMA,
    )
    .await;
    assert!(tables.is_empty(), "down must drop every table: {tables:?}");

    for type_name in ["tenant_tier", "user_role"] {
        assert!(
            enum_labels(pool, type_name).await.is_empty(),
            "down must drop the {type_name} enum"
        );
    }

    let schema_present =
        sqlx::query("SELECT 1 FROM information_schema.schemata WHERE schema_name = $1")
            .bind(GLOBAL_CATALOG_SCHEMA)
            .fetch_optional(pool)
            .await
            .expect("information_schema.schemata should be readable");
    assert!(
        schema_present.is_some(),
        "down must leave the shared catalog schema in place"
    );

    let extension = sqlx::query("SELECT 1 FROM pg_extension WHERE extname = 'uuid-ossp'")
        .fetch_optional(pool)
        .await
        .expect("pg_extension should be readable");
    assert!(
        extension.is_some(),
        "down must leave the shared uuid-ossp extension in place"
    );
}

#[tokio::test]
async fn global_catalog_migration_materializes_the_ported_alembic_revision() {
    let harness = match PostgresHarness::start().await {
        Ok(harness) => harness,
        Err(error) => {
            eprintln!(
                "Global Catalog structural test skipped because neither {TEST_DATABASE_URL_ENV} nor a usable testcontainers runtime is available: {error}"
            );
            return;
        }
    };

    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&harness.url)
        .await
        .expect("introspection pool should connect");
    let conn = Database::connect(&harness.url)
        .await
        .expect("SeaORM connection should open");

    Migration
        .up(&SchemaManager::new(&conn))
        .await
        .expect("the Global Catalog migration should apply to an empty database");

    assert_extension_and_enums(&pool).await;
    assert_tenants_shape(&pool).await;
    assert_users_shape(&pool).await;
    assert_tenant_assignments_shape(&pool).await;
    assert_internal_dms_shape(&pool).await;
    assert_foreign_key_actions(&pool).await;
    assert_indexes(&pool).await;
    assert_no_empty_search_path_object(&pool).await;
    assert_entities_read_the_migrated_schema(&pool, &conn).await;
    assert_down_reverses_the_migration(&pool, &conn).await;

    pool.close().await;
    drop(harness);
}
