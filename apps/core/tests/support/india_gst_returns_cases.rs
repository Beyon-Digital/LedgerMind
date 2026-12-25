//! Shared database cases for India GST returns
//! (`.kiro/specs/india-gst-returns/`). Used by `tests/india_gst_returns_db.rs`
//! (any reachable Postgres) and by the container suite
//! (`tests-container/tests/india_gst_returns.rs`), so one body of assertions
//! runs against both. Every case takes a registry and a tenant whose schema
//! already holds the whole tenant template. The plumbing (tenants, drafts,
//! issues) is the Phase 5c suite's own.

use core_lib::db::DbRegistry;
use core_lib::finance::authorization::{self, ResolvedExecutionContext};
use core_lib::finance::commands::uow::Execution;
use core_lib::finance::commands::CommandError;
use core_lib::tax::returns::{self, preferences, Frequency};
use proptest::prelude::*;
use sea_orm::{ConnectionTrait, DatabaseConnection, DatabaseTransaction, TransactionTrait};
use serde_json::Value as Json;
use uuid::Uuid;

#[path = "tax_determination_cases.rs"]
mod base;

pub use base::{prepare_tenant, Tenant};

use base::{check, count, enable_determining_india, key};

// ---------------------------------------------------------------------------
// plumbing
// ---------------------------------------------------------------------------

/// A transaction on the tenant's schema, for calling a read directly. The
/// connection is returned beside it so the pool outlives the transaction.
async fn begin(reg: &DbRegistry, t: &Tenant) -> (DatabaseConnection, DatabaseTransaction) {
    let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
    let tx = conn.begin().await.expect("begin");
    tx.execute_unprepared(&format!(
        "SET LOCAL search_path TO \"{}\", public",
        t.schema
    ))
    .await
    .expect("search_path");
    (conn, tx)
}

/// How a command ended: its result, or the reason it was refused.
fn ended(result: Result<Execution, CommandError>) -> Result<Json, String> {
    base::ended(result, |e| e.reason().to_string())
}

fn uuid(s: &str) -> Uuid {
    s.parse().expect("uuid")
}

fn day(s: &str) -> chrono::NaiveDate {
    base::date(s).naive()
}

/// The same person on another channel: how everything an AI does on their
/// behalf arrives.
async fn mcp_context(reg: &DbRegistry, t: &Tenant) -> ResolvedExecutionContext {
    authorization::resolve_mcp(
        reg,
        &t.tctx,
        &authorization::RequestSelection {
            entity_id: Some(t.ctx.entity_id()),
            book_id: Some(t.book_id),
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("mcp context")
}

/// A second India registration beside the first. The app enables one per
/// workspace, so the row is written directly; every read and command here
/// already takes the registration it is about.
async fn second_registration(reg: &DbRegistry, t: &Tenant, state: &str) -> Uuid {
    let id = Uuid::new_v4();
    base::exec(
        reg,
        &t.schema,
        &format!(
            "ALTER TABLE tenant_tax_registrations \
                 DROP CONSTRAINT IF EXISTS tenant_tax_registrations_pack_id_jurisdiction_key; \
             INSERT INTO tenant_tax_registrations \
                 (id, pack_id, pack_version, jurisdiction, registration_number, account_map) \
             SELECT '{id}', pack_id, pack_version, jurisdiction, '{}', account_map \
             FROM tenant_tax_registrations WHERE pack_id = 'in-gst'",
            base::gstin_in(state)
        ),
    )
    .await;
    id
}

// ---------------------------------------------------------------------------
// Filing preferences and the calendar (slice 1)
// ---------------------------------------------------------------------------

fn preference(
    registration: Uuid,
    version: i32,
    frequency: Frequency,
    from: &str,
) -> preferences::SavePreferences {
    preferences::SavePreferences {
        registration_id: registration,
        expected_version: version,
        frequency,
        effective_from: from.into(),
    }
}

async fn calendar(reg: &DbRegistry, t: &Tenant, from: &str, to: &str, today: &str) -> Json {
    let (_conn, tx) = begin(reg, t).await;
    let read = returns::calendar::read(
        &tx,
        &t.ctx.entity_id(),
        None,
        day(from),
        day(to),
        day(today),
    )
    .await
    .expect("calendar");
    tx.rollback().await.ok();
    read
}

/// Requirements 1.1 to 1.6 and 12.5: each save is a revision, a stale one is
/// refused, a change around quarterly filing starts with a quarter, only a
/// person acting directly may save, and the calendar follows with the dates
/// the pack states. A second registration keeps its own preferences.
pub async fn preferences_drive_each_registrations_calendar(reg: &DbRegistry, t: &Tenant) {
    let first = uuid(&enable_determining_india(reg, t).await);
    let second = second_registration(reg, t, "07").await;
    let save =
        |input| async move { ended(preferences::save(reg, &t.ctx, &key("pref"), input).await) };

    let read = calendar(reg, t, "2026-10-01", "2026-12-01", "2026-11-15").await;
    let of = |read: &Json, id: Uuid| -> Json {
        read["registrations"]
            .as_array()
            .expect("registrations")
            .iter()
            .find(|r| r["registration_id"] == id.to_string())
            .cloned()
            .expect("the registration")
    };
    let mine = of(&read, first);
    assert_eq!(mine["preferences"]["is_default"], true);
    assert_eq!(mine["preferences"]["frequency"], "MONTHLY");
    let row = |r: &Json| {
        (
            r["form"].as_str().unwrap_or_default().to_string(),
            r["period"].as_str().unwrap_or_default().to_string(),
            r["due_on"].as_str().unwrap_or_default().to_string(),
            r["status"].as_str().unwrap_or_default().to_string(),
        )
    };
    let rows: Vec<_> = mine["returns"]
        .as_array()
        .expect("returns")
        .iter()
        .map(row)
        .collect();
    let want = [
        ("GSTR1", "2026-10", "2026-11-11", "OVERDUE"),
        ("GSTR3B", "2026-10", "2026-11-20", "DUE_SOON"),
        ("GSTR1", "2026-11", "2026-12-11", "NOT_DUE"),
        ("GSTR3B", "2026-11", "2026-12-20", "NOT_DUE"),
        ("GSTR1", "2026-12", "2027-01-11", "NOT_DUE"),
        ("GSTR3B", "2026-12", "2027-01-20", "NOT_DUE"),
    ]
    .map(|(a, b, c, d)| (a.to_string(), b.to_string(), c.to_string(), d.to_string()));
    assert_eq!(rows, want);

    assert_eq!(
        save(preference(second, 0, Frequency::Quarterly, "2026-11")).await,
        Err(
            "effective_from:a change to or from quarterly filing starts in April, July, \
             October or January"
                .to_string()
        )
    );
    let saved = save(preference(second, 0, Frequency::Quarterly, "2026-10"))
        .await
        .expect("saved");
    assert_eq!(saved["version"], 1);
    assert_eq!(
        save(preference(second, 0, Frequency::Monthly, "2027-01")).await,
        Err(format!("tax_filing_preferences:{second}")),
        "a stale revision changes nothing"
    );
    let read = calendar(reg, t, "2026-10-01", "2026-12-01", "2026-11-15").await;
    assert_eq!(
        of(&read, first),
        mine,
        "the other registration is untouched"
    );
    let theirs = of(&read, second);
    let rows: Vec<_> = theirs["returns"]
        .as_array()
        .expect("returns")
        .iter()
        .map(row)
        .collect();
    // Delhi files its quarterly GSTR-3B by the 24th.
    let want = [
        ("GSTR1", "2026-Q3", "2027-01-13", "NOT_DUE"),
        ("GSTR3B", "2026-Q3", "2027-01-24", "NOT_DUE"),
    ]
    .map(|(a, b, c, d)| (a.to_string(), b.to_string(), c.to_string(), d.to_string()));
    assert_eq!(rows, want);

    // The same person, through an AI, may not.
    let mcp = mcp_context(reg, t).await;
    assert_eq!(
        ended(
            preferences::save(
                reg,
                &mcp,
                &key("pref"),
                preference(second, 1, Frequency::Monthly, "2027-01"),
            )
            .await
        ),
        Err("person_required".to_string())
    );
    assert_eq!(
        count(
            reg,
            &t.schema,
            "SELECT count(*)::text AS v FROM tax_filing_preferences"
        )
        .await,
        1
    );
    assert_eq!(
        save(preference(Uuid::new_v4(), 0, Frequency::Monthly, "2026-04"))
            .await
            .unwrap_err()
            .split(':')
            .next(),
        Some("gst_registration")
    );
}

// ---------------------------------------------------------------------------
// Append-only history
// ---------------------------------------------------------------------------

/// One statement that would rewrite history.
fn rewrite() -> impl Strategy<Value = (&'static str, &'static str)> {
    (
        prop::sample::select(returns::APPEND_ONLY_TABLES.to_vec()),
        prop::sample::select(vec!["UPDATE", "DELETE", "TRUNCATE"]),
    )
}

/// Property 13: History is append-only. Every table of this module refuses to
/// change, remove or truncate a row, whoever asks and however often, and the
/// list of those tables is the list of tables the module's migrations made.
/// Validates: Requirements 7.6, 8.5, 12.3.
pub async fn p13_history_is_append_only(reg: &DbRegistry, t: &Tenant) {
    let registration = uuid(&enable_determining_india(reg, t).await);
    ended(
        preferences::save(
            reg,
            &t.ctx,
            &key("pref"),
            preference(registration, 0, Frequency::Monthly, "2026-04"),
        )
        .await,
    )
    .expect("preferences");
    history_is_append_only(reg, t).await;
}

async fn history_is_append_only(reg: &DbRegistry, t: &Tenant) {
    for table in returns::APPEND_ONLY_TABLES {
        let rows = count(
            reg,
            &t.schema,
            &format!("SELECT count(*)::text AS v FROM {table}"),
        )
        .await;
        assert!(rows > 0, "{table} has nothing to protect in this case");
    }
    check(100, rewrite(), |(table, verb)| async move {
        let sql = match verb {
            "UPDATE" => format!("UPDATE {table} SET command_id = command_id"),
            "DELETE" => format!("DELETE FROM {table}"),
            _ => format!("TRUNCATE {table} CASCADE"),
        };
        let (_conn, tx) = begin(reg, t).await;
        let done = tx.execute_unprepared(&sql).await;
        tx.rollback().await.ok();
        match done {
            Ok(_) => Err(format!("{sql} was allowed")),
            Err(e) if e.to_string().contains("append_only_violation") => Ok(()),
            Err(e) => Err(format!("{sql} failed for another reason: {e}")),
        }
    });
}
