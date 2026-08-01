//! Structural assertions for the hand-ported tenant-template migrations.
//!
//! This is the Rust counterpart of the Legacy `test_db_ai_money_columns_example.py`
//! and `test_db_append_only_events_property.py` structural halves. It applies
//! [`m0001_create_tenant_template_tables`] and [`m0002_enforce_events_append_only`]
//! into a real, empty PostgreSQL — through the *same* mechanism the migrator will
//! use, a `CREATE SCHEMA` plus a transaction-scoped `SET LOCAL search_path`, since
//! the template set is deliberately unqualified — and then introspects
//! `information_schema` and `pg_catalog` for the specific tables, columns,
//! precisions, constraints, indexes, function, trigger, and privilege the ported
//! Alembic revisions materialized.
//!
//! Three live behaviours are asserted that no DB-free structural test can reach:
//!
//! * every monetary column reports `numeric(28,4)` (Requirement 4.11);
//! * `UPDATE` and `DELETE` on `events` are both rejected with the
//!   `restrict_violation` error code and leave the targeted row present and
//!   unchanged, while `INSERT` continues to be accepted (Requirements 4.12, 4.13);
//! * `TRUNCATE` is no longer granted to `PUBLIC`.
//!
//! It also asserts the set is genuinely **schema-agnostic**: the same two
//! migrations are applied into two differently named schemas of one database, and
//! each carries its own independent copy of every object — the property that makes
//! one versioned template serve every pool schema and silo database alike.
//!
//! Toolchain resilience: when neither `FINOPS_DB_MIGRATION_TEST_URL` nor a usable
//! testcontainers runtime is available the test reports the skip and returns,
//! mirroring the crate's existing DB-backed properties P1 and P2.
//!
//! **Validates: Requirements 4.11, 4.12**

use std::{collections::BTreeSet, env};

use finops_db::migrations::{
    m0001_create_tenant_template_tables::{
        self, MONETARY_COLUMNS, MONETARY_PRECISION, MONETARY_SCALE, TEMPLATE_TABLES,
    },
    m0002_enforce_events_append_only::{
        self, EVENTS_APPEND_ONLY_TRIGGER, REJECT_EVENT_MUTATION_FUNCTION,
    },
};
use sea_orm::{ConnectOptions, ConnectionTrait, Database, DatabaseConnection, Statement};
use sea_orm_migration::{MigrationTrait, SchemaManager};
use sqlx::{PgPool, Row, postgres::PgPoolOptions};
use testcontainers::{
    ContainerAsync, GenericImage, ImageExt,
    core::{IntoContainerPort, WaitFor},
    runners::AsyncRunner,
};

const TEST_DATABASE_URL_ENV: &str = "FINOPS_DB_MIGRATION_TEST_URL";
const POSTGRES_PORT: u16 = 5432;

/// Two differently named targets, standing for a pool schema and a silo.
const PRIMARY_SCHEMA: &str = "tenant_template_structural";
const SECOND_SCHEMA: &str = "tenant_template_structural_two";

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

async fn unprepared(conn: &DatabaseConnection, sql: &str) {
    conn.execute_unprepared(sql)
        .await
        .unwrap_or_else(|error| panic!("{sql} should succeed: {error}"));
}

/// Apply both template migrations into `schema`, exactly as the migrator will:
/// create the schema, pin the search path for the session, then run `up`.
///
/// The template set is unqualified by design, so the search path *is* the target
/// binding. Applying it here through that same mechanism is what makes this test
/// a check on the migrations rather than on a schema prefix baked into them.
///
/// Two details of that binding are load-bearing and are therefore reproduced
/// here rather than papered over:
///
/// * **The pool is pinned to one connection.** `search_path` is a session
///   setting, so a multi-connection pool would apply it to one connection and
///   then run DDL on another. The migrator scopes its own `SET LOCAL` inside a
///   single transaction, which achieves the same single-session guarantee.
/// * **`public` trails the target.** `uuid-ossp` is a *database-scoped* extension
///   whose functions live in exactly one schema, and the ported revision creates
///   it with a bare `IF NOT EXISTS`. Unless `public` (where it lands) stays
///   resolvable, `uuid_generate_v4()` would resolve for whichever target
///   happened to create the extension first and for no other. The target leads
///   the list, so every unqualified object the migration creates still lands in
///   the target and nowhere else.
async fn apply_template(url: &str, schema: &str) -> DatabaseConnection {
    let mut options = ConnectOptions::new(url.to_owned());
    options.max_connections(1).min_connections(1);
    let conn = Database::connect(options)
        .await
        .expect("SeaORM connection should open");

    // Put uuid-ossp where the Legacy default creation target put it. Under
    // `schema_translate_map` the ambient search_path stayed `"$user", public`, so
    // the revision's bare `CREATE EXTENSION IF NOT EXISTS` landed the extension
    // in `public`; that statement then no-ops for every subsequent target.
    unprepared(
        &conn,
        r#"CREATE EXTENSION IF NOT EXISTS "uuid-ossp" WITH SCHEMA public"#,
    )
    .await;
    unprepared(&conn, &format!("CREATE SCHEMA IF NOT EXISTS {schema}")).await;
    unprepared(&conn, &format!("SET search_path TO {schema}, public")).await;

    let manager = SchemaManager::new(&conn);
    m0001_create_tenant_template_tables::Migration
        .up(&manager)
        .await
        .expect("the tenant-template base migration should apply");
    m0002_enforce_events_append_only::Migration
        .up(&manager)
        .await
        .expect("the append-only migration should apply");
    conn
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

async fn table_names(pool: &PgPool, schema: &str) -> BTreeSet<String> {
    scalars(
        pool,
        "SELECT table_name FROM information_schema.tables \
         WHERE table_schema = $1 AND table_type = 'BASE TABLE'",
        schema,
    )
    .await
}

/// `(is_nullable, data_type, udt_name, column_default)` for one migrated column.
async fn column(
    pool: &PgPool,
    schema: &str,
    table: &str,
    column: &str,
) -> (String, String, String, Option<String>) {
    let row = sqlx::query(
        "SELECT is_nullable, data_type, udt_name, column_default \
         FROM information_schema.columns \
         WHERE table_schema = $1 AND table_name = $2 AND column_name = $3",
    )
    .bind(schema)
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

async fn assert_every_template_table_exists(pool: &PgPool, schema: &str) {
    let expected: BTreeSet<String> = TEMPLATE_TABLES
        .iter()
        .map(|table| (*table).to_owned())
        .collect();
    assert_eq!(
        table_names(pool, schema).await,
        expected,
        "the target schema must hold exactly the twelve ported template tables"
    );
}

/// Requirement 4.11: every monetary column reports `numeric(28,4)`.
async fn assert_monetary_columns_are_numeric_28_4(pool: &PgPool, schema: &str) {
    for (table, column_name) in MONETARY_COLUMNS {
        let row = sqlx::query(
            "SELECT data_type, numeric_precision, numeric_scale \
             FROM information_schema.columns \
             WHERE table_schema = $1 AND table_name = $2 AND column_name = $3",
        )
        .bind(schema)
        .bind(table)
        .bind(column_name)
        .fetch_optional(pool)
        .await
        .expect("information_schema should be readable")
        .unwrap_or_else(|| panic!("monetary column {table}.{column_name} is missing"));

        let data_type: String = row.get("data_type");
        let precision: i32 = row.get("numeric_precision");
        let scale: i32 = row.get("numeric_scale");
        assert_eq!(data_type, "numeric", "{table}.{column_name} data type");
        assert_eq!(
            (precision as u32, scale as u32),
            (MONETARY_PRECISION, MONETARY_SCALE),
            "{table}.{column_name} must be numeric(28,4)"
        );
    }

    // The whole-schema sweep: no column of any template table may be a binary
    // float, and no `NUMERIC` column may carry an unexpected precision/scale.
    let rows = sqlx::query(
        "SELECT table_name, column_name, data_type, numeric_precision, numeric_scale \
         FROM information_schema.columns WHERE table_schema = $1",
    )
    .bind(schema)
    .fetch_all(pool)
    .await
    .expect("information_schema should be readable");
    for row in rows {
        let table: String = row.get("table_name");
        let column_name: String = row.get("column_name");
        let data_type: String = row.get("data_type");
        assert!(
            !matches!(data_type.as_str(), "real" | "double precision"),
            "{table}.{column_name} must not be a binary float, found {data_type}"
        );
        if data_type == "numeric" {
            let precision: i32 = row.get("numeric_precision");
            let scale: i32 = row.get("numeric_scale");
            let expected = if column_name == "match_confidence" {
                // The advisory confidence score, deliberately not money.
                (5, 4)
            } else {
                (MONETARY_PRECISION as i32, MONETARY_SCALE as i32)
            };
            assert_eq!(
                (precision, scale),
                expected,
                "{table}.{column_name} precision and scale"
            );
        }
    }
}

async fn assert_ported_constraints_and_indexes(pool: &PgPool, schema: &str) {
    // events: BIGSERIAL identity, the event_id unique constraint, and the named
    // unique_aggregate_version constraint.
    let (nullable, data_type, _, default) = column(pool, schema, "events", "id").await;
    assert_eq!(nullable, "NO");
    assert_eq!(data_type, "bigint");
    assert!(
        default
            .as_deref()
            .unwrap_or_default()
            .contains("events_id_seq"),
        "events.id must be BIGSERIAL: {default:?}"
    );

    let (_, _, _, default) = column(pool, schema, "events", "event_id").await;
    assert!(
        default
            .as_deref()
            .unwrap_or_default()
            .contains("uuid_generate_v4"),
        "events.event_id must default to uuid_generate_v4(): {default:?}"
    );

    let named = scalars(
        pool,
        "SELECT kcu.column_name FROM information_schema.table_constraints tc \
         JOIN information_schema.key_column_usage kcu \
           ON tc.constraint_name = kcu.constraint_name \
          AND tc.constraint_schema = kcu.constraint_schema \
         WHERE tc.constraint_schema = $1 \
           AND tc.constraint_name = 'unique_aggregate_version'",
        schema,
    )
    .await;
    assert_eq!(
        named,
        BTreeSet::from(["aggregate_id".to_owned(), "version".to_owned()]),
        "unique_aggregate_version must cover exactly (aggregate_id, version)"
    );

    let turn_index = scalars(
        pool,
        "SELECT kcu.column_name FROM information_schema.table_constraints tc \
         JOIN information_schema.key_column_usage kcu \
           ON tc.constraint_name = kcu.constraint_name \
          AND tc.constraint_schema = kcu.constraint_schema \
         WHERE tc.constraint_schema = $1 \
           AND tc.constraint_name = 'unique_session_turn_index'",
        schema,
    )
    .await;
    assert_eq!(
        turn_index,
        BTreeSet::from(["session_id".to_owned(), "turn_index".to_owned()]),
        "unique_session_turn_index must cover exactly (session_id, turn_index)"
    );

    // JSONB, not JSON.
    for (table, column_name) in [
        ("events", "data"),
        ("events", "metadata"),
        ("ai_suggestions", "payload"),
        ("ai_automation_definitions", "trigger"),
        ("ai_automation_definitions", "steps"),
        ("ai_automation_definitions", "action"),
    ] {
        let (_, _, udt, _) = column(pool, schema, table, column_name).await;
        assert_eq!(udt, "jsonb", "{table}.{column_name} must be JSONB");
    }

    // The five ported indexes.
    let indexes = scalars(
        pool,
        "SELECT indexname FROM pg_indexes WHERE schemaname = $1",
        schema,
    )
    .await;
    for expected in [
        "idx_events_search",
        "idx_ledger_accounts",
        "idx_ai_chat_turns_session",
        "idx_ai_automation_runs_definition",
        "idx_ai_action_audit_tenant",
    ] {
        assert!(
            indexes.contains(expected),
            "missing {expected}: {indexes:?}"
        );
    }

    // The three ported foreign keys and their ON DELETE actions.
    let rows = sqlx::query(
        "SELECT c.conrelid::regclass::text AS child, c.confdeltype::text AS on_delete \
         FROM pg_constraint c \
         JOIN pg_namespace n ON n.oid = c.connamespace \
         WHERE n.nspname = $1 AND c.contype = 'f'",
    )
    .bind(schema)
    .fetch_all(pool)
    .await
    .expect("pg_constraint should be readable");
    let mut actions: Vec<(String, String)> = rows
        .into_iter()
        .map(|row| {
            (
                row.get::<String, _>("child"),
                row.get::<String, _>("on_delete"),
            )
        })
        .collect();
    actions.sort();
    // 'c' = CASCADE, 'a' = NO ACTION.
    assert_eq!(
        actions,
        vec![
            (format!("{schema}.ai_automation_runs"), "c".to_owned()),
            (format!("{schema}.ai_chat_turns"), "c".to_owned()),
            (format!("{schema}.projected_ledger_entries"), "a".to_owned()),
        ],
        "the three ported foreign keys and their ON DELETE actions must match"
    );
}

/// Requirement 4.12: the function, the trigger, and the revoked privilege.
async fn assert_append_only_objects_exist(pool: &PgPool, schema: &str) {
    let function = sqlx::query(
        "SELECT l.lanname::text AS language FROM pg_proc p \
         JOIN pg_namespace n ON n.oid = p.pronamespace \
         JOIN pg_language l ON l.oid = p.prolang \
         WHERE n.nspname = $1 AND p.proname = $2",
    )
    .bind(schema)
    .bind(REJECT_EVENT_MUTATION_FUNCTION)
    .fetch_optional(pool)
    .await
    .expect("pg_proc should be readable")
    .expect("reject_event_mutation must exist in the target schema");
    assert_eq!(
        function.get::<String, _>("language"),
        "plpgsql",
        "the ported function is plpgsql"
    );

    let trigger = sqlx::query(
        "SELECT t.tgtype::int AS tgtype FROM pg_trigger t \
         JOIN pg_class c ON c.oid = t.tgrelid \
         JOIN pg_namespace n ON n.oid = c.relnamespace \
         WHERE n.nspname = $1 AND c.relname = 'events' AND t.tgname = $2",
    )
    .bind(schema)
    .bind(EVENTS_APPEND_ONLY_TRIGGER)
    .fetch_optional(pool)
    .await
    .expect("pg_trigger should be readable")
    .expect("the events_append_only trigger must exist on events");

    // pg_trigger.tgtype bit flags: 1 = ROW, 2 = BEFORE, 4 = INSERT,
    // 8 = DELETE, 16 = UPDATE.
    let tgtype: i32 = trigger.get("tgtype");
    assert_eq!(tgtype & 1, 1, "the trigger must be FOR EACH ROW");
    assert_eq!(tgtype & 2, 2, "the trigger must be BEFORE");
    assert_eq!(tgtype & 8, 8, "the trigger must fire on DELETE");
    assert_eq!(tgtype & 16, 16, "the trigger must fire on UPDATE");
    assert_eq!(
        tgtype & 4,
        0,
        "the trigger must NOT fire on INSERT — inserts stay accepted"
    );

    let truncate_granted: bool = sqlx::query(
        "SELECT has_table_privilege('public', format('%I.events', $1::text), 'TRUNCATE') AS granted",
    )
    .bind(schema)
    .fetch_one(pool)
    .await
    .expect("has_table_privilege should be readable")
    .get("granted");
    assert!(
        !truncate_granted,
        "TRUNCATE must be revoked from PUBLIC — a row trigger cannot catch it"
    );
}

/// Requirements 4.12, 4.13: `INSERT` is accepted; `UPDATE` and `DELETE` are
/// rejected with `restrict_violation` and leave the row present and unchanged.
async fn assert_events_is_append_only_live(pool: &PgPool, schema: &str) {
    let insert = format!(
        "INSERT INTO {schema}.events \
         (aggregate_type, aggregate_id, version, event_type, data, metadata) \
         VALUES ('JournalEntry', '00000000-0000-0000-0000-000000000001', 1, \
                 'JournalEntryBooked', '{{\"amount\":\"10.0000\"}}'::jsonb, '{{}}'::jsonb)"
    );
    sqlx::query(&insert)
        .execute(pool)
        .await
        .expect("INSERT into the append-only log must be accepted");

    let original: (String, i32) = {
        let row = sqlx::query(&format!(
            "SELECT event_type, version FROM {schema}.events ORDER BY id LIMIT 1"
        ))
        .fetch_one(pool)
        .await
        .expect("the inserted event must be readable");
        (row.get("event_type"), row.get("version"))
    };

    for mutation in [
        format!("UPDATE {schema}.events SET event_type = 'Tampered'"),
        format!("UPDATE {schema}.events SET version = version + 1 WHERE version = 1"),
        format!("DELETE FROM {schema}.events"),
        format!("DELETE FROM {schema}.events WHERE version = 1"),
    ] {
        let error = sqlx::query(&mutation)
            .execute(pool)
            .await
            .expect_err(&format!("{mutation} must be rejected"));
        let code = error
            .as_database_error()
            .and_then(sqlx::error::DatabaseError::code)
            .map(|code| code.to_string())
            .unwrap_or_default();
        assert_eq!(
            code, "23001",
            "{mutation} must fail with restrict_violation, got {error}"
        );
        assert!(
            error.to_string().contains("append-only"),
            "the ported message must surface: {error}"
        );
    }

    let after: (String, i32) = {
        let row = sqlx::query(&format!(
            "SELECT event_type, version FROM {schema}.events ORDER BY id LIMIT 1"
        ))
        .fetch_one(pool)
        .await
        .expect("the rejected mutations must leave the row present");
        (row.get("event_type"), row.get("version"))
    };
    assert_eq!(
        after, original,
        "a rejected mutation must leave the targeted row unchanged"
    );

    let count: i64 = sqlx::query(&format!("SELECT count(*) AS total FROM {schema}.events"))
        .fetch_one(pool)
        .await
        .expect("the events table must still be readable")
        .get("total");
    assert_eq!(count, 1, "no row may have been removed");

    // A second INSERT still succeeds: enforcement constrains mutation only.
    sqlx::query(&format!(
        "INSERT INTO {schema}.events \
         (aggregate_type, aggregate_id, version, event_type, data, metadata) \
         VALUES ('JournalEntry', '00000000-0000-0000-0000-000000000001', 2, \
                 'JournalEntryBooked', '{{}}'::jsonb, '{{}}'::jsonb)"
    ))
    .execute(pool)
    .await
    .expect("appending after a rejected mutation must still be accepted");
}

/// Exact decimals survive the round trip through `NUMERIC(28,4)` at both
/// magnitude extremes and both signs.
async fn assert_monetary_values_round_trip(pool: &PgPool, schema: &str) {
    sqlx::query(&format!(
        "INSERT INTO {schema}.chart_of_accounts \
         (account_number, account_name, account_type, current_balance) \
         VALUES ('1000', 'Cash', 'ASSET', '-999999999999999999999999.9999'::numeric)"
    ))
    .execute(pool)
    .await
    .expect("a full-width negative amount must be storable");

    let balance: String = sqlx::query(&format!(
        "SELECT current_balance::text AS balance FROM {schema}.chart_of_accounts \
         WHERE account_number = '1000'"
    ))
    .fetch_one(pool)
    .await
    .expect("the stored balance must be readable")
    .get("balance");
    assert_eq!(
        balance, "-999999999999999999999999.9999",
        "NUMERIC(28,4) must preserve the value exactly"
    );

    // The ported zero default renders at scale 4.
    sqlx::query(&format!(
        "INSERT INTO {schema}.chart_of_accounts \
         (account_number, account_name, account_type) VALUES ('2000', 'AP', 'LIABILITY')"
    ))
    .execute(pool)
    .await
    .expect("the ported zero default must apply");
    let defaulted: String = sqlx::query(&format!(
        "SELECT current_balance::text AS balance FROM {schema}.chart_of_accounts \
         WHERE account_number = '2000'"
    ))
    .fetch_one(pool)
    .await
    .expect("the defaulted balance must be readable")
    .get("balance");
    assert_eq!(defaulted, "0.0000");
}

/// The set is schema-agnostic: the same migrations applied to a second target
/// produce an independent, identical copy of every object.
async fn assert_the_template_is_schema_agnostic(pool: &PgPool) {
    assert_every_template_table_exists(pool, SECOND_SCHEMA).await;
    assert_monetary_columns_are_numeric_28_4(pool, SECOND_SCHEMA).await;
    assert_ported_constraints_and_indexes(pool, SECOND_SCHEMA).await;
    assert_append_only_objects_exist(pool, SECOND_SCHEMA).await;

    // uuid-ossp is database-scoped: exactly one copy, resident in `public`, and
    // shared by every target. It is not a per-target object.
    let extension_schemas = scalars(
        pool,
        "SELECT n.nspname::text FROM pg_extension e \
         JOIN pg_namespace n ON n.oid = e.extnamespace WHERE e.extname = 'uuid-ossp'",
        "",
    )
    .await;
    assert_eq!(
        extension_schemas,
        BTreeSet::from(["public".to_owned()]),
        "uuid-ossp must be a single database-scoped extension, not a per-target one"
    );

    // Each target owns its own function — the trigger in one schema cannot be
    // satisfied by the other's.
    let functions = scalars(
        pool,
        "SELECT n.nspname::text FROM pg_proc p \
         JOIN pg_namespace n ON n.oid = p.pronamespace \
         WHERE p.proname = 'reject_event_mutation'",
        "",
    )
    .await;
    assert!(functions.contains(PRIMARY_SCHEMA), "{functions:?}");
    assert!(functions.contains(SECOND_SCHEMA), "{functions:?}");

    // Rows are independent: the primary target holds events, the second is empty.
    let second_count: i64 = sqlx::query(&format!(
        "SELECT count(*) AS total FROM {SECOND_SCHEMA}.events"
    ))
    .fetch_one(pool)
    .await
    .expect("the second target's events table must be readable")
    .get("total");
    assert_eq!(
        second_count, 0,
        "the two targets must not share the same table"
    );
}

async fn assert_down_reverses_both_migrations(
    pool: &PgPool,
    conn: &DatabaseConnection,
    schema: &str,
) {
    // `down` on the append-only revision must precede the base revision's, since
    // the trigger hangs off the table the base revision drops.
    let manager = SchemaManager::new(conn);
    m0002_enforce_events_append_only::Migration
        .down(&manager)
        .await
        .expect("down should remove the append-only enforcement");

    // With the trigger gone, mutation is possible again — proving the trigger,
    // not some other artifact, was the thing rejecting it.
    conn.execute(Statement::from_string(
        conn.get_database_backend(),
        format!("DELETE FROM {schema}.events"),
    ))
    .await
    .expect("with the trigger dropped, DELETE must be accepted again");

    m0001_create_tenant_template_tables::Migration
        .down(&manager)
        .await
        .expect("down should drop every template object");

    assert!(
        table_names(pool, schema).await.is_empty(),
        "down must drop every template table"
    );

    let functions = sqlx::query(
        "SELECT 1 FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace \
         WHERE n.nspname = $1 AND p.proname = $2",
    )
    .bind(schema)
    .bind(REJECT_EVENT_MUTATION_FUNCTION)
    .fetch_optional(pool)
    .await
    .expect("pg_proc should be readable");
    assert!(functions.is_none(), "down must drop the trigger function");

    let extension = sqlx::query("SELECT 1 FROM pg_extension WHERE extname = 'uuid-ossp'")
        .fetch_optional(pool)
        .await
        .expect("pg_extension should be readable");
    assert!(
        extension.is_some(),
        "down must leave the shared, database-scoped uuid-ossp extension in place"
    );
}

#[tokio::test]
async fn tenant_template_migrations_materialize_the_ported_alembic_revisions() {
    let harness = match PostgresHarness::start().await {
        Ok(harness) => harness,
        Err(error) => {
            eprintln!(
                "Tenant-template structural test skipped because neither {TEST_DATABASE_URL_ENV} nor a usable testcontainers runtime is available: {error}"
            );
            return;
        }
    };

    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&harness.url)
        .await
        .expect("introspection pool should connect");

    let primary = apply_template(&harness.url, PRIMARY_SCHEMA).await;
    let _second = apply_template(&harness.url, SECOND_SCHEMA).await;

    assert_every_template_table_exists(&pool, PRIMARY_SCHEMA).await;
    assert_monetary_columns_are_numeric_28_4(&pool, PRIMARY_SCHEMA).await;
    assert_ported_constraints_and_indexes(&pool, PRIMARY_SCHEMA).await;
    assert_append_only_objects_exist(&pool, PRIMARY_SCHEMA).await;
    assert_events_is_append_only_live(&pool, PRIMARY_SCHEMA).await;
    assert_monetary_values_round_trip(&pool, PRIMARY_SCHEMA).await;
    assert_the_template_is_schema_agnostic(&pool).await;
    assert_down_reverses_both_migrations(&pool, &primary, PRIMARY_SCHEMA).await;

    pool.close().await;
    drop(harness);
}
