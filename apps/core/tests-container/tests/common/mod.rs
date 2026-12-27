//! Shared testcontainers helpers for DB-backed integration tests.

#![allow(dead_code)]

use core_lib::config::{DbTarget, Settings};
use sea_orm::{ConnectionTrait, Database, DatabaseConnection, DbErr, Statement};
use testcontainers::runners::AsyncRunner;
use testcontainers::ContainerAsync;
use testcontainers_modules::postgres::Postgres;
use uuid::Uuid;

pub mod v2_client;

/// Developer opt-out for container-backed tests (handoff §HC01).
///
/// Value-aware: only an explicit truthy value disables the suite. A bare
/// `SKIP_DOCKER_TESTS=0` (or `false`, `no`, `off`, or empty) still RUNS the
/// tests — the historical `is_ok()` presence check treated `=0` as a skip,
/// which is exactly the unsafe semantics CI must not allow. CI/evidence runs
/// never set this var; when it is unset and Docker is missing, the test
/// bodies fail (fail-closed) rather than silently passing.
pub fn docker_tests_disabled() -> bool {
    match std::env::var("SKIP_DOCKER_TESTS") {
        Ok(v) => matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        ),
        Err(_) => false,
    }
}

/// The password of every database container this process starts, made for it.
fn db_password() -> &'static str {
    static PASSWORD: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    PASSWORD.get_or_init(|| Uuid::new_v4().simple().to_string())
}

/// Where a database on one of those containers is reached.
pub fn database_url(host: &str, port: impl std::fmt::Display, name: &str) -> String {
    let password = db_password();
    format!("postgres://postgres:{password}@{host}:{port}/{name}")
}

/// Start one PostgreSQL 16 container and return (container, base URL).
///
/// A container can report started before its host port is mapped, or accept its
/// first connection late. Retry the whole start a few times (dropping the
/// failed container) instead of failing a suite run on that race.
pub async fn start_postgres() -> (ContainerAsync<Postgres>, String, String, String) {
    let mut last = String::new();
    for attempt in 1..=5u32 {
        match try_start_postgres().await {
            Ok(started) => return started,
            Err(e) => {
                eprintln!("postgres container start attempt {attempt} failed: {e}");
                last = e;
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            }
        }
    }
    panic!("postgres container did not start after 5 attempts: {last}");
}

async fn try_start_postgres() -> Result<(ContainerAsync<Postgres>, String, String, String), String>
{
    let container = Postgres::default()
        .with_password(db_password())
        .start()
        .await
        .map_err(|e| format!("start: {e}"))?;
    let host = container
        .get_host()
        .await
        .map_err(|e| format!("host: {e}"))?;
    // The port mapping can lag the started signal; poll it briefly.
    let mut port = None;
    for _ in 0..40 {
        match container.get_host_port_ipv4(5432).await {
            Ok(p) => {
                port = Some(p);
                break;
            }
            Err(_) => tokio::time::sleep(std::time::Duration::from_millis(250)).await,
        }
    }
    let port = port.ok_or_else(|| "port 5432 was never mapped".to_string())?;
    let host = host.to_string();
    let url = database_url(&host, port, "postgres");
    Ok((container, url, host, port.to_string()))
}

/// Create an empty database over the admin connection.
pub async fn create_database(base_url: &str, name: &str) {
    // A freshly started container can accept the first connection a moment
    // after it reports ready (the init server restarts); retry briefly instead
    // of failing a whole suite run on that race.
    let mut attempt = 0u32;
    let conn = loop {
        match Database::connect(base_url).await {
            Ok(conn) => break conn,
            Err(e) if attempt < 40 => {
                attempt += 1;
                eprintln!("admin connect attempt {attempt} failed: {e}");
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            }
            Err(e) => panic!("admin connect failed after {attempt} retries: {e}"),
        }
    };
    conn.execute_unprepared(&format!("CREATE DATABASE \"{name}\""))
        .await
        .expect("create database");
}

/// Build a `Settings` pair pointing both environments at distinct databases on
/// the same container instance (mirrors the reference fixtures).
pub fn settings_for(host: &str, port: u16, catalog_db: &str, pool_db: &str) -> Settings {
    let target = |db: &str| DbTarget::new(host, port, db, "postgres", db_password());
    Settings {
        global_catalog: target(catalog_db),
        tenant_pool: target(pool_db),
    }
}

/// Canonical introspection — the Rust mirror of
/// `dump_alembic_head_schema._canonical_structure` (same queries, same shape).
pub async fn canonical_structure(
    conn: &DatabaseConnection,
    schema: &str,
) -> Result<serde_json::Value, DbErr> {
    let exclude = "('alembic_version', 'seaql_migrations')";

    let tables = query_strings(
        conn,
        &format!(
            "SELECT table_name FROM information_schema.tables \
             WHERE table_schema = '{schema}' AND table_type = 'BASE TABLE' \
             AND table_name NOT IN {exclude} ORDER BY table_name"
        ),
    )
    .await?;

    let column_rows = conn
        .query_all(Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            format!(
                "SELECT table_name, column_name, data_type, udt_name, is_nullable, \
                 column_default, character_maximum_length \
                 FROM information_schema.columns \
                 WHERE table_schema = '{schema}' AND table_name NOT IN {exclude} \
                 ORDER BY table_name, column_name"
            ),
        ))
        .await?;
    let mut columns: Vec<serde_json::Value> = Vec::with_capacity(column_rows.len());
    for row in column_rows {
        let default: Option<String> = row
            .try_get::<Option<String>>("", "column_default")?
            .map(|d| d.replace(schema, "{SCHEMA}"));
        columns.push(serde_json::json!([
            row.try_get::<String>("", "table_name")?,
            row.try_get::<String>("", "column_name")?,
            row.try_get::<String>("", "data_type")?,
            row.try_get::<String>("", "udt_name")?,
            row.try_get::<String>("", "is_nullable")?,
            default,
            row.try_get::<Option<i32>>("", "character_maximum_length")?,
        ]));
    }
    columns.sort_by_key(|a| a.to_string());

    // Enums.
    let enum_rows = conn
        .query_all(Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            format!(
                "SELECT t.typname, e.enumlabel FROM pg_type t \
                 JOIN pg_enum e ON e.enumtypid = t.oid \
                 JOIN pg_namespace n ON n.oid = t.typnamespace \
                 WHERE n.nspname = '{schema}' ORDER BY t.typname, e.enumsortorder"
            ),
        ))
        .await?;
    let mut enums_map: std::collections::BTreeMap<String, Vec<String>> =
        std::collections::BTreeMap::new();
    for row in enum_rows {
        enums_map
            .entry(row.try_get::<String>("", "typname")?)
            .or_default()
            .push(row.try_get::<String>("", "enumlabel")?);
    }

    // Constraints grouped with ordered columns.
    let constraint_rows = conn
        .query_all(Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            format!(
                "SELECT tc.table_name, tc.constraint_type, tc.constraint_name, kcu.column_name \
                 FROM information_schema.table_constraints tc \
                 JOIN information_schema.key_column_usage kcu \
                   ON tc.constraint_name = kcu.constraint_name \
                  AND tc.constraint_schema = kcu.constraint_schema \
                 WHERE tc.table_schema = '{schema}' \
                   AND tc.constraint_type IN ('PRIMARY KEY', 'UNIQUE', 'FOREIGN KEY') \
                 ORDER BY tc.table_name, tc.constraint_type, tc.constraint_name, kcu.ordinal_position"
            ),
        ))
        .await?;
    let mut grouped: std::collections::BTreeMap<(String, String, String), Vec<String>> =
        std::collections::BTreeMap::new();
    for row in constraint_rows {
        grouped
            .entry((
                row.try_get::<String>("", "table_name")?,
                row.try_get::<String>("", "constraint_type")?,
                row.try_get::<String>("", "constraint_name")?,
            ))
            .or_default()
            .push(row.try_get::<String>("", "column_name")?);
    }
    let mut constraints: Vec<serde_json::Value> = grouped
        .into_iter()
        .map(|((t, ty, n), cols)| serde_json::json!([t, ty, n, cols]))
        .collect();
    constraints.sort_by_key(|a| a.to_string());

    // Indexes (definition text carries the schema name → placeholder it).
    let index_rows = conn
        .query_all(Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            format!(
                "SELECT indexname, indexdef FROM pg_indexes \
                 WHERE schemaname = '{schema}' AND tablename NOT IN {exclude} \
                 ORDER BY indexname"
            ),
        ))
        .await?;
    let mut indexes: Vec<serde_json::Value> = Vec::with_capacity(index_rows.len());
    for row in index_rows {
        let def: String = row.try_get("", "indexdef")?;
        indexes.push(serde_json::json!([
            row.try_get::<String>("", "indexname")?,
            def.replace(schema, "{SCHEMA}"),
        ]));
    }

    Ok(serde_json::json!({
        "tables": tables,
        "columns": columns,
        "enums": enums_map,
        "constraints": constraints,
        "indexes": indexes,
    }))
}

async fn query_strings(conn: &DatabaseConnection, sql: &str) -> Result<Vec<String>, DbErr> {
    let rows = conn
        .query_all(Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            sql.to_string(),
        ))
        .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push(row.try_get::<String>("", "table_name").map_err(|_| {
            DbErr::Custom("query_strings expects a 'table_name' column".to_string())
        })?);
    }
    Ok(out)
}
