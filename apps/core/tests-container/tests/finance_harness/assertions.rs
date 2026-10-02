//! Unchanged-state assertion helpers for balances, events, receipts, and
//! outbox tables.
//!
//! The contract for P06+ workers (receipt/effect/outbox tables arrive with
//! the command kernel): take [`snapshot_financial_state`] before and after a
//! contested operation and call [`assert_state_unchanged`] — any drift in
//! `chart_of_accounts`, `projected_ledger_entries`, `events`,
//! `command_receipts`, `command_effects`, `outbox_events`, or
//! `outbox_deliveries` fails with a row-level diff.
//!
//! Tables that do not exist yet snapshot as `exists: false` — a later
//! migration that creates them changes `exists`, so a table silently
//! appearing or disappearing is itself a detectable diff, never a silent
//! pass (FIN-018).
//!
//! Reads here take a plain `DatabaseConnection` and use schema-qualified
//! names; cross-tenant scoping proofs use [`scoped_rows`] through
//! `SET LOCAL search_path`.

use core_lib::identifiers::assert_safe_schema_name;
use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr, Statement};

/// An ordered, comparable snapshot of one logical table.
#[derive(Debug, Clone, PartialEq)]
pub struct RowSet {
    pub label: String,
    /// Whether the table existed at snapshot time. `false` rows are always
    /// empty; an exists→!exists (or inverse) change is a diff.
    pub exists: bool,
    /// Canonical row texts — one `t::text` composite per row, sorted.
    pub rows: Vec<String>,
}

/// Snapshot an arbitrary table as sorted row texts. Panics-class error via
/// `DbErr` when the table is absent — use [`snapshot_table_optional`] for
/// contract tables that may not exist yet.
pub async fn snapshot_table(
    conn: &DatabaseConnection,
    schema: &str,
    table: &str,
) -> Result<RowSet, DbErr> {
    let qname = qualified(schema, table);
    let rows = query_rows(
        conn,
        &format!("SELECT t::text AS row_repr FROM {qname} t ORDER BY 1"),
    )
    .await?;
    Ok(RowSet {
        label: format!("{schema}.{table}"),
        exists: true,
        rows,
    })
}

/// Snapshot a table that may not exist (receipt/effect/outbox contracts
/// land with P06/P08). `exists: false` is itself asserted on.
pub async fn snapshot_table_optional(
    conn: &DatabaseConnection,
    schema: &str,
    table: &str,
) -> Result<RowSet, DbErr> {
    let label = format!("{schema}.{table}");
    let exists = table_exists(conn, schema, table).await?;
    if !exists {
        return Ok(RowSet {
            label,
            exists: false,
            rows: Vec::new(),
        });
    }
    let mut rs = snapshot_table(conn, schema, table).await?;
    rs.label = label;
    Ok(rs)
}

/// Account balances + per-account projected entry counts — the semantic
/// "balances unchanged" surface for race/fault proofs.
pub async fn snapshot_balances(conn: &DatabaseConnection, schema: &str) -> Result<RowSet, DbErr> {
    let qname = qualified(schema, "chart_of_accounts");
    let entries = qualified(schema, "projected_ledger_entries");
    let rows = query_rows(
        conn,
        &format!(
            "SELECT a.account_number || '|' || a.current_balance::text || '|' || \
             (SELECT count(*) FROM {entries} e WHERE e.account_id = a.id)::text AS row_repr \
             FROM {qname} a ORDER BY 1"
        ),
    )
    .await?;
    Ok(RowSet {
        label: format!("{schema}.<balances>"),
        exists: true,
        rows,
    })
}

/// The append-only event stream (`events`) as (aggregate_id, version)
/// history — replay/dedupe proofs diff this.
pub async fn snapshot_events(conn: &DatabaseConnection, schema: &str) -> Result<RowSet, DbErr> {
    let qname = qualified(schema, "events");
    let rows = query_rows(
        conn,
        &format!(
            "SELECT aggregate_id::text || '|' || version::text || '|' || event_type || '|' || \
             event_id::text || '|' || data::text || '|' || metadata::text AS row_repr \
             FROM {qname} ORDER BY 1"
        ),
    )
    .await?;
    Ok(RowSet {
        label: format!("{schema}.events"),
        exists: true,
        rows,
    })
}

/// Contract receipt tables (P06): `command_receipts`, `command_effects`.
pub async fn snapshot_receipts(
    conn: &DatabaseConnection,
    schema: &str,
) -> Result<(RowSet, RowSet), DbErr> {
    Ok((
        snapshot_table_optional(conn, schema, "command_receipts").await?,
        snapshot_table_optional(conn, schema, "command_effects").await?,
    ))
}

/// Contract outbox tables (P08): `outbox_events`, `outbox_deliveries`.
pub async fn snapshot_outbox(
    conn: &DatabaseConnection,
    schema: &str,
) -> Result<(RowSet, RowSet), DbErr> {
    Ok((
        snapshot_table_optional(conn, schema, "outbox_events").await?,
        snapshot_table_optional(conn, schema, "outbox_deliveries").await?,
    ))
}

/// One-call financial-state snapshot — balances, events, receipts, outbox.
/// This is the headline "state unchanged" surface for contested operations.
#[derive(Debug)]
pub struct StateSnapshot {
    pub balances: RowSet,
    pub events: RowSet,
    pub command_receipts: RowSet,
    pub command_effects: RowSet,
    pub outbox_events: RowSet,
    pub outbox_deliveries: RowSet,
}

pub async fn snapshot_financial_state(
    conn: &DatabaseConnection,
    schema: &str,
) -> Result<StateSnapshot, DbErr> {
    let (command_receipts, command_effects) = snapshot_receipts(conn, schema).await?;
    let (outbox_events, outbox_deliveries) = snapshot_outbox(conn, schema).await?;
    Ok(StateSnapshot {
        balances: snapshot_balances(conn, schema).await?,
        events: snapshot_events(conn, schema).await?,
        command_receipts,
        command_effects,
        outbox_events,
        outbox_deliveries,
    })
}

/// Assert two snapshots of the same logical table are identical. Panics with
/// a row-level diff (added/removed, up to 8 each) naming `what`.
pub fn assert_unchanged(before: &RowSet, after: &RowSet, what: &str) {
    if before.exists != after.exists {
        panic!(
            "{what} changed: '{}' existence flipped ({} → {})",
            before.label, before.exists, after.exists
        );
    }
    if before.rows == after.rows {
        return;
    }
    // Multiset diff — snapshots are small; match each `before` row against
    // an unmatched `after` row.
    let mut added = after.rows.clone();
    let mut removed: Vec<String> = Vec::new();
    for row in &before.rows {
        match added.iter().position(|r| r == row) {
            Some(pos) => {
                added.remove(pos);
            }
            None => removed.push(row.clone()),
        }
    }
    panic!(
        "{what} changed in '{}': {} added, {} removed\nadded: {:?}\nremoved: {:?}",
        before.label,
        added.len(),
        removed.len(),
        truncate(added),
        truncate(removed),
    );
}

/// Assert a full financial-state snapshot is unchanged (balances + events +
/// receipts + outbox).
pub fn assert_state_unchanged(before: &StateSnapshot, after: &StateSnapshot) {
    assert_unchanged(&before.balances, &after.balances, "balances");
    assert_unchanged(&before.events, &after.events, "events");
    assert_unchanged(
        &before.command_receipts,
        &after.command_receipts,
        "command_receipts",
    );
    assert_unchanged(
        &before.command_effects,
        &after.command_effects,
        "command_effects",
    );
    assert_unchanged(&before.outbox_events, &after.outbox_events, "outbox_events");
    assert_unchanged(
        &before.outbox_deliveries,
        &after.outbox_deliveries,
        "outbox_deliveries",
    );
}

/// Read all rows of `table` through a transaction scoped by `SET LOCAL
/// search_path` — the same resolution path routed queries take — so tests
/// assert what a *scoped* reader sees (tenant-isolation proofs).
pub async fn scoped_rows(
    conn: &DatabaseConnection,
    schema: &str,
    table: &str,
) -> Result<Vec<String>, DbErr> {
    let tx = sea_orm::TransactionTrait::begin(conn).await?;
    assert_safe_schema_name(schema).map_err(|e| DbErr::Custom(e.to_string()))?;
    assert_safe_schema_name(table).map_err(|e| DbErr::Custom(e.to_string()))?;
    tx.execute_unprepared(&format!("SET LOCAL search_path TO \"{schema}\""))
        .await?;
    let rows = tx
        .query_all(Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            format!("SELECT t::text AS row_repr FROM \"{table}\" t ORDER BY 1"),
        ))
        .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push(row.try_get::<String>("", "row_repr")?);
    }
    tx.rollback().await?;
    Ok(out)
}

/// `events` row count for a schema.
pub async fn event_count(conn: &DatabaseConnection, schema: &str) -> Result<i64, DbErr> {
    let qname = qualified(schema, "events");
    let row = conn
        .query_one(Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            format!("SELECT count(*)::bigint AS n FROM {qname}"),
        ))
        .await?
        .ok_or_else(|| DbErr::Custom("count returned no row".into()))?;
    row.try_get("", "n")
}

/// Whether `schema`.`table` exists (`to_regclass` — NULL when absent).
pub async fn table_exists(
    conn: &DatabaseConnection,
    schema: &str,
    table: &str,
) -> Result<bool, DbErr> {
    let qualified_name = format!("{schema}.{table}");
    let row = conn
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT to_regclass($1)::text IS NOT NULL AS present",
            [qualified_name.into()],
        ))
        .await?
        .ok_or_else(|| DbErr::Custom("to_regclass returned no row".into()))?;
    row.try_get("", "present")
}

fn qualified(schema: &str, table: &str) -> String {
    let s = assert_safe_schema_name(schema).expect("schema passes identifier gate");
    let t = assert_safe_schema_name(table).expect("table passes identifier gate");
    format!("\"{s}\".\"{t}\"")
}

async fn query_rows(conn: &DatabaseConnection, sql: &str) -> Result<Vec<String>, DbErr> {
    let rows = conn
        .query_all(Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            sql.to_string(),
        ))
        .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push(row.try_get::<String>("", "row_repr")?);
    }
    Ok(out)
}

fn truncate(mut v: Vec<String>) -> Vec<String> {
    v.truncate(8);
    v.into_iter()
        .map(|s| {
            if s.len() > 160 {
                format!("{}…", &s[..160])
            } else {
                s
            }
        })
        .collect()
}
