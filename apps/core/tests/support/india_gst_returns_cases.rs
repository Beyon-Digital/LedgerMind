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
use core_lib::finance::commercial::documents::types::DocumentKind;
use core_lib::tax::returns::reads::{self, Page};
use core_lib::tax::returns::{self, preferences, Frequency, ReturnForm, TaxPeriod};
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

/// Draft and issue one document on `on`: each line is an item and its net
/// price. The tax is the pack's own.
async fn issued(
    reg: &DbRegistry,
    t: &Tenant,
    kind: DocumentKind,
    party: Uuid,
    lines: &[(Uuid, &str)],
    on: &str,
) -> Uuid {
    let (header, version) = drafted(reg, t, kind, party, lines, on).await;
    base::issue_on(reg, t, header, version, None, on).await;
    header
}

async fn drafted(
    reg: &DbRegistry,
    t: &Tenant,
    kind: DocumentKind,
    party: Uuid,
    lines: &[(Uuid, &str)],
    on: &str,
) -> (Uuid, i64) {
    let lines = lines
        .iter()
        .map(|(item, price)| {
            let mut line = base::tline(Some(*item), None);
            line.unit_price = (*price).to_string();
            line
        })
        .collect();
    let mut spec = base::tdraft(t, kind, party, lines);
    spec.tax.tax_date = Some(base::date(on));
    base::draft(reg, t, spec).await
}

/// A bill that came through the payables intake, which records the supplier's
/// own number; its invoice date there is [`base::POST_DATE`].
async fn registered_bill(
    reg: &DbRegistry,
    t: &Tenant,
    party: Uuid,
    lines: &[(Uuid, &str)],
    number: &str,
    on: &str,
) -> Uuid {
    let (header, _) = drafted(reg, t, DocumentKind::Bill, party, lines, on).await;
    base::register_bill(reg, t, header, number)
        .await
        .expect("registered");
    let version = base::header_version(reg, t, header).await;
    base::issue_on(reg, t, header, version, None, on).await;
    header
}

fn period(start: &str) -> TaxPeriod {
    TaxPeriod::parse(start, 1).expect("a month")
}

const ALL: Page = Page {
    offset: 0,
    limit: 500,
};

async fn preview(
    reg: &DbRegistry,
    t: &Tenant,
    registration: &Uuid,
    form: ReturnForm,
    month: &str,
) -> Json {
    let (_conn, tx) = begin(reg, t).await;
    let read = reads::preview(
        &tx,
        &t.ctx.entity_id(),
        registration,
        form,
        period(month),
        ALL,
    )
    .await
    .expect("preview");
    tx.rollback().await.ok();
    read
}

/// The rows of a table list as `code taxable igst cgst sgst`.
fn tables(list: &Json) -> Vec<String> {
    list.as_array()
        .expect("tables")
        .iter()
        .map(|s| {
            let text = |v: &Json| v.as_str().unwrap_or_default().to_string();
            [
                text(&s["code"]),
                text(&s["taxable"]),
                text(&s["tax"]["igst"]),
                text(&s["tax"]["cgst"]),
                text(&s["tax"]["sgst"]),
            ]
            .join(" ")
        })
        .collect()
}

/// The codes of the exceptions about one document.
fn codes_of(read: &Json, header: Uuid) -> Vec<String> {
    read["exceptions"]
        .as_array()
        .expect("exceptions")
        .iter()
        .filter(|e| e["header_id"] == header.to_string())
        .map(|e| e["code"].as_str().unwrap_or_default().to_string())
        .collect()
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
// Book records (slice 2)
// ---------------------------------------------------------------------------

/// Requirements 2.1 to 2.11 on documents issued through the real commands: an
/// invoice at two rates, a consumer sale, an export, a credit note, a void, a
/// bill from the payables intake, one issued directly and a debit note land in
/// the tables of their month with the ledger's exact figures, and a sale that
/// belongs to another GSTIN is in neither.
pub async fn previews_follow_issued_documents(reg: &DbRegistry, t: &Tenant) {
    base::activate_canonical_lane(reg, t).await;
    let own = uuid(&enable_determining_india(reg, t).await);
    let c = base::cast(reg, t).await;
    base::exec(
        reg,
        &t.schema,
        &format!(
            "UPDATE catalog_items SET hsn_sac = '8471', row_version = row_version + 1 \
             WHERE catalog_item_id = '{}'",
            c.goods_5
        ),
    )
    .await;
    let june = "2026-06-15";
    let (work, goods) = (c.service_18, c.goods_5);
    let two_rates = issued(
        reg,
        t,
        DocumentKind::Invoice,
        c.same_state,
        &[(work, "1000.00000000"), (goods, "200.00000000")],
        june,
    )
    .await;
    let consumer = issued(
        reg,
        t,
        DocumentKind::Invoice,
        c.unregistered,
        &[(work, "100.05000000")],
        june,
    )
    .await;
    let export = issued(
        reg,
        t,
        DocumentKind::Invoice,
        c.abroad,
        &[(work, "5000.00000000")],
        june,
    )
    .await;
    let voided = issued(
        reg,
        t,
        DocumentKind::Invoice,
        c.same_state,
        &[(work, "700.00000000")],
        june,
    )
    .await;
    base::void_on(reg, t, voided, june).await;
    let credited = issued(
        reg,
        t,
        DocumentKind::Invoice,
        c.same_state,
        &[(work, "300.00000000")],
        june,
    )
    .await;
    let note = base::correct(reg, t, credited).await;
    let july = issued(
        reg,
        t,
        DocumentKind::Invoice,
        c.same_state,
        &[(work, "900.00000000")],
        "2026-07-01",
    )
    .await;

    let read = preview(reg, t, &own, ReturnForm::Gstr1, "2026-06").await;
    assert_eq!(
        tables(&read["sections"]),
        [
            "4-B2B 1500.0000 0.0000 122.0000 122.0000",
            "6A-EXP 5000.0000 0.0000 0.0000 0.0000",
            "7-B2CS 100.0500 18.0090 0.0000 0.0000",
            "9B-CDNR -300.0000 0.0000 -27.0000 -27.0000",
        ]
    );
    assert_eq!(read["document_count"], 5);
    assert_eq!(read["exception_counts"]["blocking"], 0);
    let listed: Vec<&str> = read["documents"]
        .as_array()
        .expect("documents")
        .iter()
        .filter_map(|d| d["header_id"].as_str())
        .collect();
    for (header, there) in [
        (two_rates, true),
        (consumer, true),
        (export, true),
        (note, true),
        (voided, false),
        (july, false),
    ] {
        assert_eq!(listed.contains(&header.to_string().as_str()), there);
    }
    let invoices = &read["series"][0];
    assert_eq!(
        (&invoices["total"], &invoices["cancelled"], &invoices["net"]),
        (&Json::from(5), &Json::from(1), &Json::from(4))
    );
    // Table 12 nets the credit note and keeps the goods apart.
    let hsn: Vec<(String, String)> = read["hsn"]
        .as_array()
        .expect("hsn")
        .iter()
        .map(|r| {
            (
                r["hsn"].as_str().unwrap_or_default().to_string(),
                r["taxable"].as_str().unwrap_or_default().to_string(),
            )
        })
        .collect();
    assert!(hsn.contains(&("8471".into(), "200.0000".into())), "{hsn:?}");
    assert!(
        hsn.contains(&("998314".into(), "1000.0000".into())),
        "{hsn:?}"
    );

    let bill = registered_bill(
        reg,
        t,
        c.same_state,
        &[(work, "400.00000000")],
        " s/1 ",
        june,
    )
    .await;
    let direct = issued(
        reg,
        t,
        DocumentKind::Bill,
        c.same_state,
        &[(work, "50.00000000")],
        june,
    )
    .await;
    let returned = base::correct(reg, t, direct).await;
    let read = preview(reg, t, &own, ReturnForm::Gstr3b, "2026-06").await;
    let of = |header: Uuid| -> Json {
        read["documents"]
            .as_array()
            .expect("documents")
            .iter()
            .find(|d| d["header_id"] == header.to_string())
            .cloned()
            .unwrap_or(Json::Null)
    };
    assert_eq!(of(bill)["supplier_ref"]["number"], " s/1 ".trim());
    assert_eq!(of(bill)["supplier_ref"]["date"], "2026-06-15");
    assert!(of(direct).get("supplier_ref").is_none());
    assert_eq!(of(returned)["kind"], "DEBIT_NOTE");
    assert_eq!(of(bill)["records"][0]["tax"]["cgst"], "36.0000");

    // A second GSTIN sees none of it.
    let other = second_registration(reg, t, "07").await;
    let theirs = preview(reg, t, &other, ReturnForm::Gstr3b, "2026-06").await;
    assert_eq!(theirs["document_count"], 0);
    assert!(theirs["exceptions"]
        .as_array()
        .expect("exceptions")
        .is_empty());
    // And a sale with no code is named, not dropped.
    let (uncoded, version) = drafted(
        reg,
        t,
        DocumentKind::Invoice,
        c.same_state,
        &[(work, "10.00000000")],
        june,
    )
    .await;
    base::issue_on(reg, t, uncoded, version, None, june).await;
    base::exec(
        reg,
        &t.schema,
        &format!(
            "ALTER TABLE commercial_line_taxes DISABLE TRIGGER USER; \
             DELETE FROM commercial_line_taxes WHERE header_id = '{uncoded}'; \
             ALTER TABLE commercial_line_taxes ENABLE TRIGGER USER"
        ),
    )
    .await;
    let read = preview(reg, t, &own, ReturnForm::Gstr1, "2026-06").await;
    assert_eq!(codes_of(&read, uncoded), ["no_gst_code"]);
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
