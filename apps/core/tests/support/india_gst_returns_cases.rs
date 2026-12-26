//! Shared database cases for India GST returns
//! (`.kiro/specs/india-gst-returns/`). Used by `tests/india_gst_returns_db.rs`
//! (any reachable Postgres) and by the container suite
//! (`tests-container/tests/india_gst_returns.rs`), so one body of assertions
//! runs against both. Every case takes a registry and a tenant whose schema
//! already holds the whole tenant template. The plumbing (tenants, drafts,
//! issues) is the Phase 5c suite's own.

use std::collections::BTreeSet;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use core_lib::auth::TenantContext;
use core_lib::config::AgentRunSettings;
use core_lib::copilot::conversations::fanout::Fanout;
use core_lib::copilot::conversations::lane::AgentRuns;
use core_lib::copilot::conversations::runner::RunnerEngine;
use core_lib::copilot::conversations::sweep;
use core_lib::db::DbRegistry;
use core_lib::finance::authorization::{self, ResolvedExecutionContext};
use core_lib::finance::commands::authority;
use core_lib::finance::commands::types::CommandEffect;
use core_lib::finance::commands::uow::Execution;
use core_lib::finance::commands::CommandError;
use core_lib::finance::commercial::documents::service as documents;
use core_lib::finance::commercial::documents::types::{
    DocumentKind, FiscalProfile, NumberingScope, SeriesUpsertSpec,
};
use core_lib::finance::copilot::act_gate;
use core_lib::finance::copilot::enterprise::{
    self as automations, ActionKind, ApprovalMode, NewAutomation, ScheduleKind, Trigger,
};
use core_lib::finance::evidence::service as evidence;
use core_lib::finance::evidence::types::{
    EncryptionStatus, OriginChannel, RecordDocumentInput, RetentionClass,
};
use core_lib::finance::jobs::host::PerEntityLane;
use core_lib::finance::jobs::ClaimSpec;
use core_lib::finance::payables::service as payables;
use core_lib::finance::payables::types::{DecideSpec, PostSpec, SubmitSpec};
use core_lib::finance::posting::{post_journal, JournalPosting, PostingLine};
use core_lib::finance::quick_entry::PurchaseFacts;
use core_lib::finance::workflow::service as workflow;
use core_lib::finance::workflow::types::{NewPolicySet, PolicyEffect};
use core_lib::media::MediaBackend;
use core_lib::tax::commands::{self as tax_commands, RegistrationRef};
use core_lib::tax::registrations::EnableRequest;
use core_lib::tax::returns::filing::{self, MarkFiled};
use core_lib::tax::returns::operator::{self, ReturnSubject};
use core_lib::tax::returns::prepare::{self, Payload, Prepare};
use core_lib::tax::returns::reads::{self, Page};
use core_lib::tax::returns::review::{self, SaveReview};
use core_lib::tax::returns::settle::{self, Challan, Reverse, Settle};
use core_lib::tax::returns::statement;
use core_lib::tax::returns::tieout::Side;
use core_lib::tax::returns::values::Heads;
use core_lib::tax::returns::{self, preferences, Frequency, ReturnForm, TaxPeriod};
use core_lib::tax::several::{self, AssignSeries};
use proptest::prelude::*;
use rig::completion::AssistantContent;
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseConnection, DatabaseTransaction, TransactionTrait};
use serde_json::{json, Value as Json};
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

/// Send one command twice with the same key and return its result. The second
/// answer is the first receipt again, and nothing was written for it.
async fn sent_twice<F>(reg: &DbRegistry, t: &Tenant, send: impl Fn() -> F) -> Json
where
    F: std::future::Future<Output = Result<Execution, CommandError>>,
{
    let written = "SELECT (SELECT count(*) FROM command_receipts) || ' ' \
         || (SELECT count(*) FROM command_effects) || ' ' \
         || (SELECT count(*) FROM book_journals) || ' ' \
         || (SELECT count(*) FROM tax_return_filings) || ' ' \
         || (SELECT count(*) FROM tax_return_settlements) AS v";
    let (first, first_effects) = match send().await {
        Ok(Execution::Committed { receipt, effects }) => (receipt, effects),
        other => panic!("the first send ended {other:?}"),
    };
    assert_eq!(first.state.as_str(), "SUCCEEDED", "{first:?}");
    let before = base::scalar(reg, &t.schema, written).await;
    let (again, again_effects) = match send().await {
        Ok(Execution::Replay { receipt, effects }) => (receipt, effects),
        other => panic!("the second send ended {other:?}"),
    };
    assert_eq!(base::scalar(reg, &t.schema, written).await, before);
    assert_eq!(again.command_id, first.command_id);
    assert_eq!(again.payload_digest, first.payload_digest);
    assert_eq!(again.state.as_str(), first.state.as_str());
    assert_eq!(again.result, first.result);
    let ids =
        |list: &[CommandEffect]| -> BTreeSet<Uuid> { list.iter().map(|e| e.effect_id).collect() };
    assert_eq!(ids(&again_effects), ids(&first_effects));
    first.result.expect("a result")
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

async fn enable_gstin(reg: &DbRegistry, t: &Tenant, gstin: &str) -> Result<Json, String> {
    let request = EnableRequest {
        pack_id: "in-gst".into(),
        jurisdiction: "IN".into(),
        registration_number: gstin.into(),
        account_map: Default::default(),
    };
    ended(tax_commands::enable(reg, &t.ctx, &key("enable"), request).await)
}

/// A second India registration beside the first, in another state.
async fn second_registration(reg: &DbRegistry, t: &Tenant, state: &str) -> Uuid {
    let done = enable_gstin(reg, t, &base::gstin_in(state))
        .await
        .expect("a second registration");
    uuid(
        done["registration"]["registration"]["id"]
            .as_str()
            .expect("id"),
    )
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
/// own number: registered, submitted, approved and posted, as the app does it.
/// Its invoice date is [`base::POST_DATE`]. The person is the workspace's only
/// approver, so may approve their own.
async fn registered_bill(
    reg: &DbRegistry,
    t: &Tenant,
    party: Uuid,
    lines: &[(Uuid, &str)],
    number: &str,
    on: &str,
) -> Uuid {
    let (header, _) = drafted(reg, t, DocumentKind::Bill, party, lines, on).await;
    let registered = base::register_bill(reg, t, header, number)
        .await
        .expect("registered");
    let bill_id = uuid(registered["bill"]["bill_id"].as_str().expect("a bill"));
    let why = |e: &core_lib::finance::payables::PayableError| e.reason().to_string();
    let submit = SubmitSpec {
        bill_id,
        accounting_date: base::date(on),
    };
    base::ended(
        payables::submit_bill(reg, &t.ctx, &key("submit"), submit).await,
        why,
    )
    .expect("submitted");
    let approve = DecideSpec {
        bill_id,
        decision: "APPROVE".into(),
        reason: None,
    };
    base::ended(
        payables::decide_bill(reg, &t.ctx, &key("approve"), approve).await,
        why,
    )
    .expect("approved");
    let post = PostSpec {
        bill_id,
        header_id: header,
        book_id: t.book_id,
        accounting_date: base::date(on),
        expected_version: base::header_version(reg, t, header).await,
    };
    base::ended(
        payables::post_bill(reg, &t.ctx, &key("post"), post).await,
        why,
    )
    .expect("posted");
    let kept = format!("SELECT lifecycle AS v FROM ap_bills WHERE header_id = '{header}'");
    assert_eq!(base::scalar(reg, &t.schema, &kept).await, "POSTED");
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
    // The note is supplied where its invoice was, and says so itself. One that
    // froze no place, as notes did at first, is still in its table.
    let place = format!(
        "SELECT place_of_supply AS v FROM commercial_document_gst_facts \
         WHERE header_id = '{note}'"
    );
    assert_eq!(base::scalar(reg, &t.schema, &place).await, "27");
    base::exec(
        reg,
        &t.schema,
        &format!(
            "ALTER TABLE commercial_document_gst_facts DISABLE TRIGGER USER; \
             UPDATE commercial_document_gst_facts SET place_of_supply = NULL \
             WHERE header_id = '{note}'; \
             ALTER TABLE commercial_document_gst_facts ENABLE TRIGGER USER"
        ),
    )
    .await;
    let older = preview(reg, t, &own, ReturnForm::Gstr1, "2026-06").await;
    assert_eq!(older["sections"], read["sections"]);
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
// Prepared versions, review decisions and the tie-out (slice 3)
// ---------------------------------------------------------------------------

fn wanted(registration: Uuid, form: ReturnForm, month: &str, version: i32) -> Prepare {
    Prepare {
        registration_id: registration,
        form,
        period_start: month.into(),
        period_months: 1,
        expected_version: version,
        automation_id: None,
    }
}

async fn prepared(
    reg: &DbRegistry,
    t: &Tenant,
    registration: Uuid,
    form: ReturnForm,
    month: &str,
    version: i32,
) -> Result<Json, String> {
    ended(
        prepare::prepare(
            reg,
            &t.ctx,
            &key("prepare"),
            wanted(registration, form, month, version),
        )
        .await,
    )
}

async fn reviewed(
    reg: &DbRegistry,
    t: &Tenant,
    registration: Uuid,
    month: &str,
    version: i32,
    changes: Json,
) -> Result<Json, String> {
    ended(
        review::save(
            reg,
            &t.ctx,
            &key("review"),
            SaveReview {
                registration_id: registration,
                period_start: month.into(),
                period_months: 1,
                expected_version: version,
                changes: changes.as_object().cloned().expect("an object"),
            },
        )
        .await,
    )
}

async fn detail(
    reg: &DbRegistry,
    t: &Tenant,
    registration: Uuid,
    form: ReturnForm,
    month: &str,
    today: &str,
) -> Json {
    let (_conn, tx) = begin(reg, t).await;
    let read = reads::detail(
        &tx,
        &t.ctx.entity_id(),
        &registration,
        form,
        period(month),
        None,
        ALL,
        day(today),
    )
    .await
    .expect("return");
    tx.rollback().await.ok();
    read
}

/// The return the books give right now, without keeping it.
async fn built(
    reg: &DbRegistry,
    t: &Tenant,
    registration: Uuid,
    form: ReturnForm,
    month: &str,
) -> Payload {
    let (_conn, tx) = begin(reg, t).await;
    let entity = t.ctx.entity_id();
    let own = returns::registration(&tx, &registration)
        .await
        .expect("registration");
    let decided = review::latest(&tx, &entity, &registration, &period(month))
        .await
        .expect("review");
    let inputs = prepare::load_inputs(&tx, &entity, &own, form, period(month), &decided)
        .await
        .expect("inputs");
    tx.rollback().await.ok();
    prepare::build(&inputs).expect("payload")
}

/// A tax-bearing journal entry a person posted by hand, 9.00 of output IGST.
async fn manual_tax_journal(reg: &DbRegistry, t: &Tenant, registration: Uuid, on: &str) {
    let line = |account: &str, debit: &str, credit: &str, tax: Option<Json>| PostingLine {
        account_number: account.into(),
        debit: debit.into(),
        credit: credit.into(),
        currency: None,
        dimension_set_id: None,
        tax,
    };
    let mut input = JournalPosting {
        idempotency_key: key("manual"),
        book_id: Some(t.book_id),
        accounting_date: base::date(on),
        description: "Tax posted by hand".into(),
        lines: vec![
            line("5000", "9.0000", "0.0000", None),
            line(
                "2130",
                "0.0000",
                "9.0000",
                Some(json!({
                    "code": "IGST18", "component": "IGST", "direction": "OUTPUT",
                    "base_amount": "50.0000", "line_seq": 1, "rate": "18",
                    "jurisdiction": "IN", "registration_id": registration.to_string(),
                })),
            ),
        ],
        source_refs: vec![],
        correlation_id: None,
        causation_id: None,
        claim_id: None,
    };
    let binding = input.claim_binding(&t.ctx, t.book_id);
    input.claim_id = Some(
        authorization::mint_claim(reg, &t.ctx, &binding)
            .await
            .expect("claim")
            .id,
    );
    ended(post_journal(reg, &t.ctx, input).await).expect("journal");
}

/// What happens to one generated document: its kind, its price in
/// ten-thousandths, whether the other party is in another state, whether a
/// note takes it back, and whether it is cancelled.
#[derive(Debug, Clone)]
struct Story {
    bill: bool,
    interstate: bool,
    price: i64,
    goods: bool,
    noted: bool,
    voided: bool,
    /// The days of June to September it happens on.
    on: usize,
    later: usize,
}

const DAYS: [&str; 6] = [
    "2026-06-15",
    "2026-06-30",
    "2026-07-01",
    "2026-08-20",
    "2026-09-01",
    "2026-09-30",
];

fn story() -> impl Strategy<Value = Story> {
    (
        any::<bool>(),
        any::<bool>(),
        1i64..90_000_000,
        any::<bool>(),
        prop::bool::weighted(0.3),
        prop::bool::weighted(0.3),
        0usize..4,
        0usize..3,
    )
        .prop_map(
            |(bill, interstate, price, goods, noted, voided, on, more)| Story {
                bill,
                interstate,
                price,
                goods,
                noted,
                voided,
                on,
                later: on + more,
            },
        )
}

/// Property 4: The signed ledger tie-out is exact. Whatever invoices, bills,
/// notes and voids are posted through the real commands, in the same month or
/// in different ones, every document in a return equals its own journal, the
/// month's ledger equals the return plus its named items, and both sides equal
/// the ledger's own tax report over the same days.
/// Validates: Requirements 4.4.
pub async fn p4_the_ledger_tie_out_is_exact(reg: &DbRegistry, t: &Tenant) {
    base::activate_canonical_lane(reg, t).await;
    let own = uuid(&enable_determining_india(reg, t).await);
    let c = base::cast(reg, t).await;
    let c = &c;
    check(100, story(), |s| async move {
        let party = if s.interstate {
            c.other_state
        } else {
            c.same_state
        };
        let item = if s.goods { c.goods_5 } else { c.service_18 };
        let price = format!("{}.{:04}0000", s.price / 10_000, s.price % 10_000);
        let kind = if s.bill {
            DocumentKind::Bill
        } else {
            DocumentKind::Invoice
        };
        let header = issued(reg, t, kind, party, &[(item, price.as_str())], DAYS[s.on]).await;
        if s.noted {
            base::correct_on(reg, t, header, DAYS[s.later]).await;
        } else if s.voided {
            base::void_on(reg, t, header, DAYS[s.later]).await;
        }
        for month in ["2026-06", "2026-07", "2026-08", "2026-09"] {
            let payload = built(reg, t, own, ReturnForm::Gstr3b, month).await;
            if !payload.tie_out.holds {
                return Err(format!(
                    "{month}: {:?} {:?}",
                    payload.tie_out, payload.exceptions
                ));
            }
            let days = period(month);
            let id = own.to_string();
            let (_conn, tx) = begin(reg, t).await;
            let report = core_lib::tax::tax_report_tx(
                &tx,
                &core_lib::accounting::ReportRange {
                    start: Some(days.start().to_string()),
                    end: Some(days.end().to_string()),
                },
                &core_lib::tax::TaxReportFilters {
                    registration_id: Some(&id),
                    jurisdiction: None,
                },
            )
            .await
            .map_err(|e| format!("{e:?}"))?;
            tx.rollback().await.ok();
            let total = |side: Side| -> Decimal {
                payload
                    .tie_out
                    .sides
                    .iter()
                    .filter(|x| x.side == side)
                    .map(|x| x.ledger.total())
                    .sum()
            };
            let money = |text: &str| text.parse::<Decimal>().expect("money");
            let input = money(&report.total_paid) + money(&report.total_input_not_creditable);
            if total(Side::Output) != money(&report.total_collected) || total(Side::Input) != input
            {
                return Err(format!("{month}: {:?} is not {report:?}", payload.tie_out));
            }
        }
        Ok(())
    });

    // Tax nobody can trace to a document stops the return.
    manual_tax_journal(reg, t, own, "2026-08-21").await;
    let payload = built(reg, t, own, ReturnForm::Gstr3b, "2026-08").await;
    assert!(!payload.tie_out.holds && payload.is_blocked());
    let output = payload
        .tie_out
        .sides
        .iter()
        .find(|s| s.side == Side::Output)
        .expect("output");
    assert_eq!(
        output.ledger - output.reported - output.named_items,
        Heads {
            igst: Decimal::from(9),
            ..Heads::default()
        }
    );
}

/// Requirements 4.1 to 4.9: preparing again without a change keeps one
/// version; a document, a review and a hand-posted tax journal each make it
/// out of date; a stale expected version, a month of a quarterly filer and an
/// AI's attempt to review are refused; and what depends on the date is worked
/// out on each read, for each registration on its own.
pub async fn versions_follow_the_books(reg: &DbRegistry, t: &Tenant) {
    base::activate_canonical_lane(reg, t).await;
    let own = uuid(&enable_determining_india(reg, t).await);
    let c = base::cast(reg, t).await;
    let form = ReturnForm::Gstr1;
    let month = "2026-06";
    let read = detail(reg, t, own, form, month, "2026-07-05").await;
    assert_eq!(read["not_ready"], json!(["not_prepared"]));

    let work = [(c.service_18, "1000.00000000")];
    issued(
        reg,
        t,
        DocumentKind::Invoice,
        c.same_state,
        &work,
        "2026-06-15",
    )
    .await;
    let first = prepared(reg, t, own, form, month, 0).await.expect("first");
    assert_eq!(
        (&first["version"], &first["unchanged"]),
        (&json!(1), &json!(false))
    );
    let again = prepared(reg, t, own, form, month, 1).await.expect("again");
    assert_eq!(
        (&again["version"], &again["unchanged"]),
        (&json!(1), &json!(true))
    );
    assert_eq!(again["payload_digest"], first["payload_digest"]);

    let read = detail(reg, t, own, form, month, "2026-06-20").await;
    assert_eq!(
        read["not_ready"],
        json!([
            "period_not_ended",
            "sales_not_confirmed",
            "purchases_not_confirmed"
        ])
    );
    assert_eq!(read["conditions"]["stale"], false);
    assert_eq!(read["conditions"]["due_on"], "2026-07-11");
    assert_eq!(read["filing_available"], false);

    let complete = json!({"sales_complete": true, "purchases_complete": true});
    let saved = reviewed(reg, t, own, month, 0, complete.clone())
        .await
        .expect("review");
    assert_eq!(saved["version"], 1);
    assert_eq!(
        reviewed(reg, t, own, month, 0, complete.clone()).await,
        Err(format!("tax_return_review:{own}"))
    );
    assert!(reviewed(reg, t, own, month, 1, json!({"guess": true}))
        .await
        .is_err());
    let nobody = Uuid::new_v4().to_string();
    assert_eq!(
        reviewed(
            reg,
            t,
            own,
            month,
            1,
            json!({"outward_treatments": {nobody.clone(): "EXEMPT"}})
        )
        .await,
        Err(format!("document:{nobody}"))
    );
    let mcp = mcp_context(reg, t).await;
    let by_ai = review::save(
        reg,
        &mcp,
        &key("review"),
        SaveReview {
            registration_id: own,
            period_start: month.into(),
            period_months: 1,
            expected_version: 1,
            changes: complete.as_object().cloned().expect("an object"),
        },
    )
    .await;
    assert_eq!(ended(by_ai), Err("person_required".to_string()));

    let read = detail(reg, t, own, form, month, "2026-07-05").await;
    assert_eq!(
        read["not_ready"],
        json!(["stale"]),
        "the review is an input"
    );
    let second = prepared(reg, t, own, form, month, 1).await.expect("second");
    assert_eq!(second["version"], 2);
    let read = detail(reg, t, own, form, month, "2026-07-05").await;
    assert_eq!(read["ready_to_export"], true, "{read}");
    assert_eq!(read["conditions"]["due_date_passed"], false);
    let read = detail(reg, t, own, form, month, "2026-07-12").await;
    assert_eq!(read["conditions"]["due_date_passed"], true);

    // One more sale, then tax posted by hand: each makes it out of date.
    issued(
        reg,
        t,
        DocumentKind::Invoice,
        c.same_state,
        &work,
        "2026-06-16",
    )
    .await;
    assert_eq!(
        prepared(reg, t, own, form, month, 1).await,
        Err(format!("tax_return:{own}"))
    );
    prepared(reg, t, own, form, month, 2).await.expect("third");
    manual_tax_journal(reg, t, own, "2026-06-17").await;
    let read = detail(reg, t, own, form, month, "2026-07-05").await;
    assert_eq!(read["not_ready"], json!(["stale"]));
    let fourth = prepared(reg, t, own, form, month, 3).await.expect("fourth");
    assert_eq!(fourth["exception_counts"]["blocking"], 1);
    let read = detail(reg, t, own, form, month, "2026-07-05").await;
    assert_eq!(read["not_ready"], json!(["blocking_exceptions"]));
    assert_eq!(read["exceptions"][0]["code"], "ledger_tieout");

    // Another GSTIN has its own returns, reviews and frequency.
    let other = second_registration(reg, t, "07").await;
    let theirs = detail(reg, t, other, form, month, "2026-07-05").await;
    assert_eq!(theirs["review"]["version"], 0);
    let empty = prepared(reg, t, other, form, month, 0)
        .await
        .expect("theirs");
    assert_eq!(empty["nil"], false, "nobody said the period is empty");
    ended(
        preferences::save(
            reg,
            &t.ctx,
            &key("pref"),
            preference(other, 0, Frequency::Quarterly, "2026-04"),
        )
        .await,
    )
    .expect("quarterly");
    assert_eq!(
        prepared(reg, t, other, form, month, 1).await,
        Err("period_not_a_filing_period".to_string())
    );
    let read = calendar(reg, t, "2026-06-01", "2026-06-01", "2026-07-05").await;
    let mine = read["registrations"]
        .as_array()
        .expect("registrations")
        .iter()
        .find(|r| r["registration_id"] == own.to_string())
        .cloned()
        .expect("own");
    assert_eq!(mine["returns"][0]["status"], "PREPARED");
    assert_eq!(mine["returns"][0]["latest_version"]["version"], 4);
    assert_eq!(mine["returns"][0]["latest_version"]["blocking"], 1);

    // Each command left its receipt and its audit row.
    let written = count(
        reg,
        &t.schema,
        "SELECT count(*)::text AS v FROM command_receipts r \
         JOIN command_audit_events a ON a.command_id = r.command_id \
         WHERE r.operation = 'tax.return.prepare' AND r.state = 'SUCCEEDED'",
    )
    .await;
    assert!(written >= 6, "{written}");
}

/// Property 15: Tenant and entity isolation. Asked by tenant B about tenant
/// A's registration, every read and command of this module answers that it
/// does not exist, and nothing of A changes.
/// Validates: Requirements 12.4.
pub async fn p15_tenant_isolation(reg: &DbRegistry, a: &Tenant, b: &Tenant) {
    base::activate_canonical_lane(reg, a).await;
    base::activate_canonical_lane(reg, b).await;
    let theirs = uuid(&enable_determining_india(reg, a).await);
    enable_determining_india(reg, b).await;
    let c = base::cast(reg, a).await;
    issued(
        reg,
        a,
        DocumentKind::Invoice,
        c.same_state,
        &[(c.service_18, "1000.00000000")],
        "2026-06-15",
    )
    .await;
    prepared(reg, a, theirs, ReturnForm::Gstr1, "2026-06", 0)
        .await
        .expect("prepared");
    let held = || async move {
        base::scalar(
            reg,
            &a.schema,
            "SELECT md5(COALESCE((SELECT string_agg(v::text, '|' ORDER BY v.command_id) \
                                  FROM tax_return_versions v), '') || \
                        COALESCE((SELECT string_agg(r::text, '|' ORDER BY r.command_id) \
                                  FROM tax_return_reviews r), '') || \
                        COALESCE((SELECT string_agg(p::text, '|' ORDER BY p.command_id) \
                                  FROM tax_filing_preferences p), '')) AS v",
        )
        .await
    };
    let guess = prop_oneof![
        3 => Just(theirs),
        1 => any::<u128>().prop_map(Uuid::from_u128)
    ];
    let form = prop::sample::select(ReturnForm::ALL.to_vec());
    check(100, (guess, form), |(id, form)| async move {
        let before = held().await;
        let absent = Err(format!("gst_registration:{id}"));
        let answers = [
            prepared(reg, b, id, form, "2026-06", 0).await,
            reviewed(reg, b, id, "2026-06", 0, json!({"sales_complete": true})).await,
            ended(
                preferences::save(
                    reg,
                    &b.ctx,
                    &key("pref"),
                    preference(id, 0, Frequency::Monthly, "2026-04"),
                )
                .await,
            ),
            file(
                reg,
                &b.ctx,
                MarkFiled {
                    registration_id: id,
                    form,
                    period_start: "2026-06".into(),
                    period_months: 1,
                    version: 1,
                    payload_digest: String::new(),
                    arn: ARN.into(),
                    filed_on: day(LATER),
                    evidence_ids: vec![Uuid::nil()],
                    gstr1_filed_elsewhere: false,
                    notes: String::new(),
                },
            )
            .await,
            settled(
                reg,
                &b.ctx,
                payment(id, "2026-06", Uuid::nil(), Uuid::nil(), (0, 0)),
            )
            .await,
            ended(
                settle::reverse(
                    reg,
                    &b.ctx,
                    &key("undo"),
                    Reverse {
                        registration_id: id,
                        period_start: "2026-06".into(),
                        period_months: 1,
                        settlement_id: Uuid::nil(),
                        reversal_date: day(LATER),
                        reason: "No".into(),
                    },
                    day(LATER),
                )
                .await,
            ),
        ];
        if let Some(other) = answers.iter().find(|x| **x != absent) {
            return Err(format!("tenant B reached {id}: {other:?}"));
        }
        let (_conn, tx) = begin(reg, b).await;
        let entity = b.ctx.entity_id();
        let read = reads::detail(
            &tx,
            &entity,
            &id,
            form,
            period("2026-06"),
            None,
            ALL,
            day("2026-07-05"),
        )
        .await
        .map_err(|e| e.reason().to_string());
        let shown = reads::preview(&tx, &entity, &id, form, period("2026-06"), ALL)
            .await
            .map_err(|e| e.reason().to_string());
        tx.rollback().await.ok();
        if read != absent || shown != absent {
            return Err(format!("tenant B read {id}: {read:?} {shown:?}"));
        }
        if held().await != before {
            return Err("tenant A changed".to_string());
        }
        Ok(())
    });
}

// ---------------------------------------------------------------------------
// GSTR-2B (slice 4)
// ---------------------------------------------------------------------------

/// A vault of its own for one case.
fn vault() -> MediaBackend {
    let root = std::env::temp_dir().join(format!("lm-gst-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&root).expect("vault");
    MediaBackend::Local { root }
}

/// Upload a file and register it as evidence of `kind`.
async fn evidence_of(
    reg: &DbRegistry,
    t: &Tenant,
    media: &MediaBackend,
    kind: &str,
    bytes: &[u8],
) -> Uuid {
    let object = core_lib::media::service::upload(
        reg,
        &t.tctx,
        media,
        "file.json",
        "application/json",
        bytes,
    )
    .await
    .expect("upload");
    let media_id = uuid(&object.id);
    evidence::record_document(
        reg,
        &t.ctx,
        &key("evidence"),
        RecordDocumentInput {
            document_type: kind.into(),
            origin_channel: OriginChannel::Web,
            received_at: None,
            retention_class: RetentionClass::Accounting,
            book_id: None,
            source_media_object_id: Some(media_id),
            source_bucket: object.bucket.clone(),
            source_object_key: object.object_key.clone(),
            checksum_sha256: object.checksum_sha256.clone(),
            encryption_status: EncryptionStatus::Unencrypted,
            detail: json!({}),
            size_bytes: Some(object.size_bytes),
            version_media_object_id: None,
        },
    )
    .await
    .expect("evidence");
    uuid(
        &base::scalar(
            reg,
            &t.schema,
            &format!(
                "SELECT evidence_id::text AS v FROM evidence_objects \
                 WHERE source_media_object_id = '{media_id}'"
            ),
        )
        .await,
    )
}

/// A supplier's invoice as a statement lists it: number, taxable value, IGST.
type Reported = (&'static str, &'static str, &'static str);

/// A GSTR-2B file for June 2026, as [`statement_file`] writes it.
fn june_statement(gstin: &str, supplier: &str, rows: &[(&str, &str, &str)]) -> String {
    statement_file("062026", gstin, supplier, rows)
}

/// A GSTR-2B file of a month, `MMYYYY`: `(supplier number, taxable, igst)` rows
/// from one supplier, dated as the payables intake dates its bills.
fn statement_file(month: &str, gstin: &str, supplier: &str, rows: &[(&str, &str, &str)]) -> String {
    let rows: Vec<String> = rows
        .iter()
        .map(|(number, taxable, igst)| {
            format!(
                "{{\"inum\":\"{number}\",\"typ\":\"R\",\"dt\":\"15-06-2026\",\"val\":1,\
                 \"txval\":{taxable},\"igst\":{igst},\"cgst\":0,\"sgst\":0,\"cess\":0,\
                 \"pos\":\"27\",\"rev\":\"N\",\"itcavl\":\"Y\"}}"
            )
        })
        .collect();
    format!(
        "{{\"data\":{{\"gstin\":\"{gstin}\",\"rtnprd\":\"{month}\",\"docdata\":{{\"b2b\":[\
         {{\"ctin\":\"{supplier}\",\"inv\":[{}]}}]}}}}}}",
        rows.join(",")
    )
}

fn attestation() -> Json {
    json!({"itc_attestation": {"conditions": {
        "business_use": true,
        "goods_or_services_received": true,
        "valid_tax_document": true,
        "supplier_tax_paid": true,
        "return_furnished": true,
        "within_time_limit": true,
        "not_blocked": true,
        "payment_rule_satisfied": true,
    }}})
}

/// Requirements 3.1 to 3.6 on real files and bills: a file for another GSTIN
/// or month, of the wrong kind or unreadable stores nothing; a good one is
/// kept once however often it is sent; a bill from the payables intake meets
/// its row, one issued directly only after a person gives the supplier's
/// number; and nothing is claimed before the conditions are attested.
pub async fn purchases_meet_the_portals_statement(reg: &DbRegistry, t: &Tenant) {
    base::activate_canonical_lane(reg, t).await;
    let own = uuid(&enable_determining_india(reg, t).await);
    let c = base::cast(reg, t).await;
    let their_gstin = base::gstin_in("06");
    let supplier = base::make_party(
        reg,
        t,
        "Gurgaon Supplies",
        Some("REGISTERED"),
        Some(&their_gstin),
        &[("BILLING", "IN", "Haryana")],
    )
    .await;
    let june = "2026-06-15";
    registered_bill(
        reg,
        t,
        supplier,
        &[(c.service_18, "1000.02000000")],
        "s/1",
        june,
    )
    .await;
    let direct = issued(
        reg,
        t,
        DocumentKind::Bill,
        supplier,
        &[(c.service_18, "500.00000000")],
        june,
    )
    .await;

    let media = vault();
    let import =
        |registration: Uuid, period: &str, evidence_id: Uuid, version: i32| statement::Import {
            registration_id: registration,
            period: period.into(),
            evidence_id,
            expected_version: version,
        };
    let good = june_statement(
        base::HOME_GSTIN,
        &their_gstin,
        &[("S/1", "1000.02", "180.00"), ("S/2", "500", "90")],
    );
    let file = evidence_of(reg, t, &media, "GSTR2B_STATEMENT", good.as_bytes()).await;
    let bill = evidence_of(reg, t, &media, "SUPPLIER_BILL", b"{}").await;
    let broken = evidence_of(reg, t, &media, "GSTR2B_STATEMENT", b"{\"data\":").await;
    let other = second_registration(reg, t, "07").await;
    for (input, reason) in [
        (import(other, "2026-06", file, 0), "gstr2b_other_gstin"),
        (import(own, "2026-07", file, 0), "gstr2b_other_period"),
        (import(own, "2026-06", bill, 0), "gstr2b_evidence_kind"),
        (import(own, "2026-06", broken, 0), "gstr2b_not_json"),
    ] {
        let done = statement::import(reg, &t.ctx, &key("2b"), input, Some(&media)).await;
        assert_eq!(ended(done), Err(reason.to_string()));
    }
    let mcp = mcp_context(reg, t).await;
    let by_ai = statement::import(
        reg,
        &mcp,
        &key("2b"),
        import(own, "2026-06", file, 0),
        Some(&media),
    )
    .await;
    assert_eq!(ended(by_ai), Err("person_required".to_string()));
    let kept = "SELECT count(*)::text AS v FROM gstr2b_statements";
    assert_eq!(count(reg, &t.schema, kept).await, 0);

    // Before a statement the return says so and claims nothing.
    let payload = built(reg, t, own, ReturnForm::Gstr3b, "2026-06").await;
    assert!(payload
        .exceptions
        .iter()
        .any(|e| e.code == "gstr2b_missing" && e.is_blocking()));
    assert!(payload.credit.expect("table 4").net().is_zero());

    for (n, unchanged) in [(0, false), (1, true)] {
        let done = statement::import(
            reg,
            &t.ctx,
            &key("2b"),
            import(own, "2026-06", file, n),
            Some(&media),
        )
        .await;
        let done = ended(done).expect("imported");
        assert_eq!((&done["version"], &done["rows"]), (&json!(1), &json!(2)));
        assert_eq!(done["unchanged"], unchanged);
        assert_eq!(done["complete"], true);
    }
    assert_eq!(count(reg, &t.schema, kept).await, 1);

    let outcome = |payload: &Payload, header: Uuid| {
        payload
            .reconciliation
            .iter()
            .find(|r| r.header_id == Some(header))
            .map(|r| format!("{:?}", r.outcome))
            .unwrap_or_default()
    };
    let payload = built(reg, t, own, ReturnForm::Gstr3b, "2026-06").await;
    assert_eq!(
        payload.reconciliation[0]
            .reference
            .as_ref()
            .map(|r| r.number.as_str()),
        Some("s/1")
    );
    assert_eq!(outcome(&payload, direct), "InBooksNotIn2b");
    assert!(
        payload.credit.expect("table 4").net().is_zero(),
        "nobody attested"
    );

    reviewed(reg, t, own, "2026-06", 0, attestation())
        .await
        .expect("attested");
    // The books hold 180.0036 of tax and the statement 180.00.
    let payload = built(reg, t, own, ReturnForm::Gstr3b, "2026-06").await;
    let igst = |payload: &Payload| payload.credit.as_ref().expect("table 4").net().igst;
    assert_eq!(igst(&payload), Decimal::from(180));

    let named = json!({"supplier_refs": {direct.to_string(): {"number": "S/2", "date": june}}});
    reviewed(reg, t, own, "2026-06", 1, named)
        .await
        .expect("named");
    let payload = built(reg, t, own, ReturnForm::Gstr3b, "2026-06").await;
    assert_eq!(outcome(&payload, direct), "Matched");
    assert_eq!(igst(&payload), Decimal::from(270));

    let (_conn, tx) = begin(reg, t).await;
    let entity = t.ctx.entity_id();
    let read = reads::gstr2b(&tx, &entity, &own, day("2026-06-01"), None, ALL)
        .await
        .expect("read");
    let theirs = reads::gstr2b(&tx, &entity, &other, day("2026-06-01"), None, ALL)
        .await
        .expect("read");
    tx.rollback().await.ok();
    assert_eq!(read["counts"], json!({"MATCHED": 2}));
    assert_eq!(read["compared_with"], "books");
    assert_eq!(read["statement"]["rows"], 2);
    assert_eq!(read["credit"]["other"]["igst"], "270.0000");
    assert!(theirs["statement"].is_null());
    assert_eq!(theirs["row_count"], 0);
}

// ---------------------------------------------------------------------------
// Liability (slice 5)
// ---------------------------------------------------------------------------

/// Requirements 6.1 to 6.5: output tax is taken from the issued documents, the
/// balance a person recorded is set against it in the lawful order, what is
/// left is cash, and without a recorded balance the credit is taken as nothing.
pub async fn liability_uses_the_recorded_balance(reg: &DbRegistry, t: &Tenant) {
    base::activate_canonical_lane(reg, t).await;
    let own = uuid(&enable_determining_india(reg, t).await);
    let c = base::cast(reg, t).await;
    let work = [(c.service_18, "1000.00000000")];
    issued(
        reg,
        t,
        DocumentKind::Invoice,
        c.same_state,
        &work,
        "2026-06-15",
    )
    .await;
    let form = ReturnForm::Gstr3b;
    reviewed(
        reg,
        t,
        own,
        "2026-06",
        0,
        json!({"claim_no_credit": true, "sales_complete": true, "purchases_complete": true}),
    )
    .await
    .expect("review");
    let payload = built(reg, t, own, form, "2026-06").await;
    assert!(!payload.is_blocked(), "{:?}", payload.exceptions);
    assert!(payload
        .exceptions
        .iter()
        .any(|e| e.code == "opening_credit_unknown"));
    assert_eq!(
        payload.liability.expect("table 6").cash.total(),
        Decimal::from(180)
    );

    let balance = json!({"opening_credit": {"igst": "100", "cgst": "0", "sgst": "0"}});
    reviewed(reg, t, own, "2026-06", 1, balance)
        .await
        .expect("balance");
    let negative = json!({"opening_credit": {"igst": "-1"}});
    assert!(reviewed(reg, t, own, "2026-06", 2, negative).await.is_err());
    prepared(reg, t, own, form, "2026-06", 0)
        .await
        .expect("prepared");
    let (_conn, tx) = begin(reg, t).await;
    let read = reads::liability(
        &tx,
        &t.ctx.entity_id(),
        &own,
        period("2026-06"),
        day("2026-07-21"),
    )
    .await
    .expect("read");
    tx.rollback().await.ok();
    assert_eq!(read["version"], 1);
    assert_eq!(read["conditions"]["due_on"], "2026-07-20");
    assert_eq!(read["conditions"]["due_date_passed"], true);
    let l = &read["liability"];
    assert_eq!(l["opening_source"], "RECORDED");
    assert_eq!(
        l["output_tax"],
        json!({"igst": "0.0000", "cgst": "90.0000", "sgst": "90.0000"})
    );
    assert_eq!(
        l["set_off"]["from_igst"],
        json!({"igst": "0.0000", "cgst": "90.0000", "sgst": "10.0000"})
    );
    assert_eq!(
        l["cash"],
        json!({"igst": "0.0000", "cgst": "0.0000", "sgst": "80.0000"})
    );
    assert_eq!(l["closing_credit"]["igst"], "0.0000");
}

// ---------------------------------------------------------------------------
// Export (slice 6)
// ---------------------------------------------------------------------------

async fn exported(
    reg: &DbRegistry,
    t: &Tenant,
    registration: Uuid,
    form: ReturnForm,
    month: &str,
    format: reads::Format,
) -> Json {
    let (_conn, tx) = begin(reg, t).await;
    let read = reads::export(
        &tx,
        &t.ctx.entity_id(),
        &registration,
        form,
        period(month),
        None,
        format,
        day("2026-07-05"),
    )
    .await
    .expect("export");
    tx.rollback().await.ok();
    read
}

/// Requirements 5.1 to 5.5: a file is given only for a current, reviewed
/// version whose rounding a person accepted; accepting it changes no version;
/// the bytes are the same every time; and a change in the books takes the file
/// away again.
pub async fn files_follow_an_accepted_version(reg: &DbRegistry, t: &Tenant) {
    base::activate_canonical_lane(reg, t).await;
    let own = uuid(&enable_determining_india(reg, t).await);
    let c = base::cast(reg, t).await;
    let form = ReturnForm::Gstr1;
    let month = "2026-06";
    let work = [(c.service_18, "1000.00500000")];
    issued(
        reg,
        t,
        DocumentKind::Invoice,
        c.other_state,
        &work,
        "2026-06-15",
    )
    .await;
    let complete = json!({"sales_complete": true, "purchases_complete": true});
    reviewed(reg, t, own, month, 0, complete)
        .await
        .expect("review");
    prepared(reg, t, own, form, month, 0)
        .await
        .expect("prepared");
    let json = reads::Format::Json;
    let read = exported(reg, t, own, form, month, json).await;
    assert_eq!(
        read["not_ready"],
        json!(["rounding_not_accepted"]),
        "{read}"
    );
    assert_eq!(
        (&read["exported"], &read["files"]),
        (&json!(false), &json!([]))
    );
    let digest = read["rounding"]["digest"].as_str().expect("digest");
    reviewed(
        reg,
        t,
        own,
        month,
        1,
        json!({"rounding_accepted": {"GSTR1": digest}}),
    )
    .await
    .expect("accepted");

    let read = exported(reg, t, own, form, month, json).await;
    assert_eq!(read["not_ready"], json!([]), "accepting is not a change");
    assert_eq!(read["format"]["schema_version"], "v4.1");
    let file = &read["files"][0];
    let content = file["content"].as_str().expect("content");
    assert!(content.starts_with(&format!(
        "{{\"gstin\":\"{}\",\"fp\":\"062026\"",
        base::HOME_GSTIN
    )));
    assert!(
        content.contains("\"txval\":1000.01,\"iamt\":180.00"),
        "{content}"
    );
    let again = exported(reg, t, own, form, month, json).await;
    assert_eq!(again["files"][0]["sha256"], file["sha256"]);
    let table = exported(
        reg,
        t,
        own,
        ReturnForm::Gstr1,
        month,
        reads::Format::parse("csv", ReturnForm::Gstr1).expect("csv"),
    )
    .await;
    // The offline tool works the tax out again and does not agree with
    // rounded values, or it does and gets the file; never part of one.
    assert_eq!(
        table["exported"] == true,
        !table["files"].as_array().expect("files").is_empty()
    );

    issued(
        reg,
        t,
        DocumentKind::Invoice,
        c.other_state,
        &work,
        "2026-06-16",
    )
    .await;
    let read = exported(reg, t, own, form, month, json).await;
    assert_eq!(read["not_ready"], json!(["stale"]));
    assert_eq!(read["files"], json!([]));
}

// ---------------------------------------------------------------------------
// Filing and what happens afterwards (slice 7)
// ---------------------------------------------------------------------------

const ARN: &str = "AA270626000001Z";
/// A day after every period these cases file.
const LATER: &str = "2027-01-31";

/// The filing of the latest version of a return, on the day its period ends.
async fn filing_of(
    reg: &DbRegistry,
    t: &Tenant,
    registration: Uuid,
    form: ReturnForm,
    month: &str,
    evidence_id: Uuid,
) -> MarkFiled {
    let read = detail(reg, t, registration, form, month, LATER).await;
    MarkFiled {
        registration_id: registration,
        form,
        period_start: month.into(),
        period_months: 1,
        version: read["version"]["version"]
            .as_i64()
            .and_then(|v| i32::try_from(v).ok())
            .expect("a version"),
        payload_digest: read["version"]["payload_digest"]
            .as_str()
            .expect("digest")
            .into(),
        arn: ARN.into(),
        filed_on: period(month).end(),
        evidence_ids: vec![evidence_id],
        gstr1_filed_elsewhere: form == ReturnForm::Gstr3b,
        notes: String::new(),
    }
}

async fn file(
    reg: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    input: MarkFiled,
) -> Result<Json, String> {
    ended(filing::mark_filed(reg, ctx, &key("filed"), input, day(LATER)).await)
}

/// The decisions of a period that claims nothing and is complete.
fn closing() -> Json {
    json!({"claim_no_credit": true, "sales_complete": true, "purchases_complete": true})
}

/// Property 12: Filing is a person's direct act and binds what was reviewed.
/// Whatever else is right, a wrong acknowledgment number, day, digest or
/// evidence, or the same person's call arriving through an AI's channel, files
/// nothing; so does a version that is out of date, superseded or blocked. A
/// return is filed once, and sending the same command again answers with the
/// first receipt. (`only_a_person_on_the_app_itself_acts_directly` covers every
/// principal and channel, and `reach` keeps the operation off every AI
/// surface.)
/// Validates: Requirements 7.1, 7.2, 7.3, 7.3a, 7.4, 7.5, 12.5.
pub async fn p12_filing_is_a_persons_direct_act(reg: &DbRegistry, t: &Tenant) {
    base::activate_canonical_lane(reg, t).await;
    let own = uuid(&enable_determining_india(reg, t).await);
    let c = base::cast(reg, t).await;
    let media = vault();
    let proof = evidence_of(reg, t, &media, "GST_ACKNOWLEDGMENT", b"arn").await;
    let mcp = mcp_context(reg, t).await;
    let june = "2026-06";
    let (one, three) = (ReturnForm::Gstr1, ReturnForm::Gstr3b);
    let work = [(c.service_18, "1000.00000000")];
    issued(
        reg,
        t,
        DocumentKind::Invoice,
        c.same_state,
        &work,
        "2026-06-15",
    )
    .await;
    reviewed(reg, t, own, june, 0, closing())
        .await
        .expect("review");
    prepared(reg, t, own, one, june, 0).await.expect("prepared");
    let good = filing_of(reg, t, own, one, june, proof).await;
    let filings = "SELECT count(*)::text AS v FROM tax_return_filings";

    let bad_arn = prop_oneof!["[0-9A-Z]{0,14}", "[0-9A-Z]{16,20}", "[0-9A-Z]{14}[a-z/ -]"];
    let spoiled = (0usize..7, bad_arn, "[0-9a-f]{64}", 1u64..400, any::<u128>());
    check(100, spoiled, |(which, arn, digest, days, id)| {
        let (mut input, mcp) = (good.clone(), &mcp);
        async move {
            let days = chrono::Days::new(days);
            match which {
                0 => input.arn = arn,
                1 => input.payload_digest = digest,
                2 => input.filed_on = period(june).end() - days,
                3 => input.filed_on = day(LATER) + days,
                4 => input.evidence_ids = vec![Uuid::from_u128(id)],
                5 => input.evidence_ids.clear(),
                _ => {}
            }
            let ctx = if which == 6 { mcp } else { &t.ctx };
            if let Ok(done) = file(reg, ctx, input).await {
                return Err(format!("filed: {done}"));
            }
            match count(reg, &t.schema, filings).await {
                0 => Ok(()),
                n => Err(format!("{n} filings were stored")),
            }
        }
    });

    // The books move on: the version is out of date, then superseded.
    issued(
        reg,
        t,
        DocumentKind::Invoice,
        c.same_state,
        &work,
        "2026-06-16",
    )
    .await;
    let stale = Err("version_stale".to_string());
    assert_eq!(file(reg, &t.ctx, good.clone()).await, stale);
    prepared(reg, t, own, one, june, 1).await.expect("again");
    assert_eq!(file(reg, &t.ctx, good.clone()).await, stale);

    let good = filing_of(reg, t, own, one, june, proof).await;
    let once = key("once");
    let done = sent_twice(reg, t, || {
        filing::mark_filed(reg, &t.ctx, &once, good.clone(), day(LATER))
    })
    .await;
    assert_eq!(done["arn"], ARN);
    assert_eq!(
        file(reg, &t.ctx, good).await,
        Err("already_filed".to_string())
    );
    assert_eq!(count(reg, &t.schema, filings).await, 1);

    // The GSTR-3B of a month whose GSTR-1 is recorded, and of one whose is not.
    prepared(reg, t, own, three, june, 0).await.expect("3B");
    let mut input = filing_of(reg, t, own, three, june, proof).await;
    input.gstr1_filed_elsewhere = false;
    let done = file(reg, &t.ctx, input).await.expect("filed");
    assert_eq!(done["gstr1_filed_elsewhere"], false);
    reviewed(reg, t, own, "2026-05", 0, closing())
        .await
        .expect("review");
    prepared(reg, t, own, three, "2026-05", 0)
        .await
        .expect("nil");
    let mut input = filing_of(reg, t, own, three, "2026-05", proof).await;
    input.gstr1_filed_elsewhere = false;
    assert_eq!(
        file(reg, &t.ctx, input.clone()).await,
        Err("gstr1_not_recorded".to_string())
    );
    input.gstr1_filed_elsewhere = true;
    let done = file(reg, &t.ctx, input).await.expect("filed");
    assert_eq!(done["gstr1_filed_elsewhere"], true);

    // A return with something unexplained in it is not filed from here.
    manual_tax_journal(reg, t, own, "2026-07-10").await;
    prepared(reg, t, own, one, "2026-07", 0)
        .await
        .expect("July");
    let input = filing_of(reg, t, own, one, "2026-07", proof).await;
    assert_eq!(
        file(reg, &t.ctx, input).await,
        Err("version_blocked".to_string())
    );
}

/// Requirements 2.3a, 2.4 and 7.6 on one bill: its credit is claimed and
/// filed; cancelled later, it stops the next return until a person has seen it
/// and then gives the credit back there; the filed period takes no new
/// version, review or frequency, and still agrees with the books when another
/// statement for it arrives.
pub async fn a_cancelled_bills_credit_comes_back_in_the_next_return(reg: &DbRegistry, t: &Tenant) {
    base::activate_canonical_lane(reg, t).await;
    let own = uuid(&enable_determining_india(reg, t).await);
    let c = base::cast(reg, t).await;
    let form = ReturnForm::Gstr3b;
    let (june, july) = ("2026-06", "2026-07");
    let their_gstin = base::gstin_in("06");
    let supplier = base::make_party(
        reg,
        t,
        "Gurgaon Supplies",
        Some("REGISTERED"),
        Some(&their_gstin),
        &[("BILLING", "IN", "Haryana")],
    )
    .await;
    let bill = issued(
        reg,
        t,
        DocumentKind::Bill,
        supplier,
        &[(c.service_18, "1000.00000000")],
        "2026-06-15",
    )
    .await;
    let media = vault();
    let proof = evidence_of(reg, t, &media, "GST_ACKNOWLEDGMENT", b"arn").await;
    let statement_of = |text: String, version: i32| {
        let media = &media;
        async move {
            let file = evidence_of(reg, t, media, "GSTR2B_STATEMENT", text.as_bytes()).await;
            let input = statement::Import {
                registration_id: own,
                period: june.into(),
                evidence_id: file,
                expected_version: version,
            };
            ended(statement::import(reg, &t.ctx, &key("2b"), input, Some(media)).await)
        }
    };
    let rows = [("S/1", "1000", "180")];
    statement_of(june_statement(base::HOME_GSTIN, &their_gstin, &rows), 0)
        .await
        .expect("statement");
    let mut decided = attestation();
    decided["sales_complete"] = json!(true);
    decided["purchases_complete"] = json!(true);
    decided["supplier_refs"] = json!({bill.to_string(): {"number": "S/1", "date": "2026-06-15"}});
    reviewed(reg, t, own, june, 0, decided)
        .await
        .expect("review");
    prepared(reg, t, own, form, june, 0)
        .await
        .expect("prepared");
    let input = filing_of(reg, t, own, form, june, proof).await;
    file(reg, &t.ctx, input).await.expect("filed");

    base::void_on(reg, t, bill, "2026-07-05").await;
    let payload = built(reg, t, own, form, july).await;
    let seen = |payload: &Payload| {
        payload
            .exceptions
            .iter()
            .find(|e| e.code == "voided_after_filing")
            .map(|e| (e.header_id, e.is_blocking()))
    };
    assert_eq!(seen(&payload), Some((Some(bill), true)));
    assert!(payload.credit.as_ref().expect("table 4").net().is_zero());
    let mut decided = closing();
    decided["voids_acknowledged"] = json!({bill.to_string(): true});
    reviewed(reg, t, own, july, 0, decided).await.expect("seen");
    let payload = built(reg, t, own, form, july).await;
    assert_eq!(seen(&payload), Some((Some(bill), false)));
    assert!(!payload.is_blocked(), "{:?}", payload.exceptions);
    assert!(payload.tie_out.holds);
    assert_eq!(
        payload.credit.expect("table 4").reversed.igst,
        Decimal::from(180)
    );

    let read = detail(reg, t, own, form, june, LATER).await;
    assert_eq!(read["filing"]["arn"], ARN);
    assert_eq!(read["conditions"]["stale"], false, "it still stands");
    assert_eq!(read["credit"]["other"]["igst"], "180.0000");
    let refused = Err("period_filed".to_string());
    assert_eq!(prepared(reg, t, own, form, june, 1).await, refused);
    assert_eq!(
        reviewed(reg, t, own, june, 1, json!({"claim_no_credit": true})).await,
        refused
    );
    // A statement may arrive after the filing; it belongs to later returns.
    let other = june_statement(base::HOME_GSTIN, &their_gstin, &[]);
    statement_of(other, 1).await.expect("a later statement");
    let read = detail(reg, t, own, form, june, LATER).await;
    assert_eq!(read["conditions"]["stale"], false, "it still stands");
    assert_eq!(read["credit"]["other"]["igst"], "180.0000");
    let quarterly = preferences::save(
        reg,
        &t.ctx,
        &key("pref"),
        preference(own, 0, Frequency::Quarterly, "2026-04"),
    )
    .await;
    assert_eq!(ended(quarterly), refused);
    let read = calendar(reg, t, "2026-06-01", "2026-06-01", LATER).await;
    let row = &read["registrations"][0]["returns"][1];
    assert_eq!(
        (&row["form"], &row["status"]),
        (&json!("GSTR3B"), &json!("FILED"))
    );
    assert_eq!(row["filing"]["arn"], ARN);
}

/// Part B of `several-gstins-and-late-credit.md` on real bills and files: two
/// June bills are filed without their credit and wait. The supplier reports one
/// in July, and the other in a June statement that is imported after June was
/// filed. July claims both, June stays as it was filed, and neither is claimed
/// again: not in August, and not for a second bill with the same number. The
/// credit cannot be filed after its last day, and it comes back when the bill
/// is cancelled.
pub async fn late_credit_is_claimed_once(reg: &DbRegistry, t: &Tenant) {
    base::activate_canonical_lane(reg, t).await;
    let own = uuid(&enable_determining_india(reg, t).await);
    let c = base::cast(reg, t).await;
    let form = ReturnForm::Gstr3b;
    let (june, july, august) = ("2026-06", "2026-07", "2026-08");
    let their_gstin = base::gstin_in("06");
    let supplier = base::make_party(
        reg,
        t,
        "Gurgaon Supplies",
        Some("REGISTERED"),
        Some(&their_gstin),
        &[("BILLING", "IN", "Haryana")],
    )
    .await;
    let work = [(c.service_18, "1000.00000000")];
    let one = registered_bill(reg, t, supplier, &work, "L/1", "2026-06-15").await;
    let two = registered_bill(reg, t, supplier, &work, "L/2", "2026-06-15").await;
    let media = vault();
    let proof = evidence_of(reg, t, &media, "GST_ACKNOWLEDGMENT", b"arn").await;
    let import = |month: &'static str, version: i32, rows: &'static [Reported]| {
        let (media, their_gstin) = (&media, &their_gstin);
        async move {
            let portal = format!("{}{}", &month[5..], &month[..4]);
            let text = statement_file(&portal, base::HOME_GSTIN, their_gstin, rows);
            let file = evidence_of(reg, t, media, "GSTR2B_STATEMENT", text.as_bytes()).await;
            let input = statement::Import {
                registration_id: own,
                period: month.into(),
                evidence_id: file,
                expected_version: version,
            };
            ended(statement::import(reg, &t.ctx, &key("2b"), input, Some(media)).await)
                .expect("statement");
        }
    };
    let mut decided = attestation();
    decided["sales_complete"] = json!(true);
    decided["purchases_complete"] = json!(true);
    let line = |payload: &Payload, header: Uuid| {
        payload
            .reconciliation
            .iter()
            .find(|r| r.header_id == Some(header))
            .map(|r| (format!("{:?}", r.outcome), r.claim_by))
    };
    let igst = |payload: &Payload| payload.credit.as_ref().expect("table 4").net().igst;
    let last = Some(day("2027-11-30"));

    // June is filed with neither bill in its statement.
    import(june, 0, &[]).await;
    reviewed(reg, t, own, june, 0, decided.clone())
        .await
        .expect("review");
    prepared(reg, t, own, form, june, 0).await.expect("June");
    let input = filing_of(reg, t, own, form, june, proof).await;
    file(reg, &t.ctx, input).await.expect("filed");

    // In July both wait, and they are no purchases of July.
    import(july, 0, &[]).await;
    reviewed(reg, t, own, july, 0, decided.clone())
        .await
        .expect("review");
    let payload = built(reg, t, own, form, july).await;
    for bill in [one, two] {
        let waits = ("WaitingForSupplier".to_string(), last);
        assert_eq!(line(&payload, bill), Some(waits));
    }
    assert!(payload.documents.is_empty() && igst(&payload).is_zero());

    // The supplier reports them, one in each statement.
    import(july, 1, &[("L/1", "1000", "180")]).await;
    let payload = built(reg, t, own, form, july).await;
    assert_eq!(igst(&payload), Decimal::from(180));
    import(june, 1, &[("L/2", "1000", "180")]).await;
    let payload = built(reg, t, own, form, july).await;
    for bill in [one, two] {
        assert_eq!(line(&payload, bill), Some(("Matched".to_string(), last)));
    }
    assert_eq!(igst(&payload), Decimal::from(360));
    assert_eq!(payload.claim_by, last);
    assert!(payload.tie_out.holds && !payload.is_blocked());
    let read = detail(reg, t, own, form, june, LATER).await;
    assert_eq!(read["conditions"]["stale"], false, "June still stands");
    assert_eq!(read["credit"]["other"]["igst"], "0.0000");

    // The credit is not filed after its last day.
    prepared(reg, t, own, form, july, 0).await.expect("July");
    let input = filing_of(reg, t, own, form, july, proof).await;
    let mut too_late = input.clone();
    too_late.filed_on = day("2027-12-01");
    let done = filing::mark_filed(reg, &t.ctx, &key("late"), too_late, day("2027-12-31")).await;
    assert_eq!(ended(done), Err("credit_time_limit_passed".to_string()));
    file(reg, &t.ctx, input).await.expect("filed");

    // In August there is nothing left to claim, whoever asks.
    let again = issued(reg, t, DocumentKind::Bill, supplier, &work, "2026-08-10").await;
    import(august, 0, &[]).await;
    decided["supplier_refs"] = json!({again.to_string(): {"number": "L/1", "date": "2026-06-15"}});
    reviewed(reg, t, own, august, 0, decided)
        .await
        .expect("review");
    let payload = built(reg, t, own, form, august).await;
    assert!(igst(&payload).is_zero());
    assert_eq!((line(&payload, one), line(&payload, two)), (None, None));
    let claimed = payload
        .exceptions
        .iter()
        .find(|e| e.code == "credit_already_claimed");
    assert_eq!(claimed.and_then(|e| e.header_id), Some(again));

    // A bill of June, claimed in July and cancelled in August.
    base::void_on(reg, t, one, "2026-08-20").await;
    let payload = built(reg, t, own, form, august).await;
    assert_eq!(payload.corrections.len(), 1);
    assert_eq!(payload.corrections[0].header_id, one);
    assert_eq!(payload.corrections[0].credit.igst, Decimal::from(180));
}

/// Something that happens to the books of June to December.
#[derive(Debug, Clone)]
enum Event {
    /// A bill or an invoice dated in this month issues now.
    Issue { bill: bool, month: usize },
    /// One of the documents is cancelled, in this month or its own.
    Void { pick: usize, month: usize },
    /// The first open month is filed.
    File,
}

fn event() -> impl Strategy<Value = Event> {
    prop_oneof![
        12 => (any::<bool>(), 0usize..7).prop_map(|(bill, month)| Event::Issue { bill, month }),
        6 => (any::<usize>(), 0usize..7).prop_map(|(pick, month)| Event::Void { pick, month }),
        1 => Just(Event::File),
    ]
}

const MONTHS: [&str; 7] = [
    "2026-06", "2026-07", "2026-08", "2026-09", "2026-10", "2026-11", "2026-12",
];

/// What the test itself knows of one document.
#[derive(Debug, Clone)]
struct Known {
    id: Uuid,
    month: usize,
    reported: bool,
    void: Option<usize>,
    corrected: bool,
}

#[derive(Debug, Clone, Default)]
struct World {
    documents: Vec<Known>,
    /// The first month that is not filed.
    open: usize,
    /// The filed versions, byte for byte.
    filed: String,
}

impl World {
    fn included(&self) -> BTreeSet<Uuid> {
        self.documents
            .iter()
            .filter(|d| d.void.is_none() && !d.reported && d.month <= self.open)
            .map(|d| d.id)
            .collect()
    }

    fn late(&self) -> BTreeSet<Uuid> {
        let here = self.included();
        self.documents
            .iter()
            .filter(|d| here.contains(&d.id) && d.month < self.open)
            .map(|d| d.id)
            .collect()
    }

    fn cancelled(&self) -> BTreeSet<Uuid> {
        self.documents
            .iter()
            .filter(|d| d.reported && !d.corrected && d.void.is_some_and(|m| m <= self.open))
            .map(|d| d.id)
            .collect()
    }
}

/// Property 21: Corrections after filing flow forward and never touch the
/// filed version. Through any sequence of documents issued, cancelled and
/// months filed, the first open month reports exactly the documents of its own
/// and of filed months that nothing has reported, names the late ones and the
/// ones cancelled since a return reported them, and its tie-out holds; the
/// filed versions keep every byte and still agree with the books.
/// Validates: Requirements 2.3a, 2.4, 7.6.
pub async fn p21_corrections_flow_forward(reg: &DbRegistry, t: &Tenant) {
    base::activate_canonical_lane(reg, t).await;
    let own = uuid(&enable_determining_india(reg, t).await);
    let c = base::cast(reg, t).await;
    let media = vault();
    let proof = evidence_of(reg, t, &media, "GST_ACKNOWLEDGMENT", b"arn").await;
    let form = ReturnForm::Gstr3b;
    let world = Mutex::new(World::default());
    let versions = "SELECT COALESCE(string_agg(f.period_start || md5(v::text), ',' \
                                               ORDER BY f.period_start), '') AS v \
                    FROM tax_return_filings f \
                    JOIN tax_return_versions v ON v.period_start = f.period_start \
                         AND v.form = f.form AND v.version = f.version";
    let (c, world) = (&c, &world);
    check(120, event(), |event| async move {
        let mut w = world.lock().expect("world").clone();
        match event {
            Event::Issue { bill, month } => {
                let kind = if bill {
                    DocumentKind::Bill
                } else {
                    DocumentKind::Invoice
                };
                let work = [(c.service_18, "1000.00000000")];
                let on = format!("{}-10", MONTHS[month]);
                let id = issued(reg, t, kind, c.same_state, &work, &on).await;
                w.documents.push(Known {
                    id,
                    month,
                    reported: false,
                    void: None,
                    corrected: false,
                });
            }
            Event::Void { pick, month } => {
                let mut open: Vec<&mut Known> = w
                    .documents
                    .iter_mut()
                    .filter(|d| d.void.is_none())
                    .collect();
                if open.is_empty() {
                    return Ok(());
                }
                let at = pick % open.len();
                let month = month.max(open[at].month);
                let on = format!("{}-20", MONTHS[month]);
                base::void_on(reg, t, open[at].id, &on).await;
                open[at].void = Some(month);
            }
            Event::File if w.open + 1 < MONTHS.len() => {
                let month = MONTHS[w.open];
                let (here, seen) = (w.included(), w.cancelled());
                let mut decided = closing();
                decided["voids_acknowledged"] = seen
                    .iter()
                    .map(|id| (id.to_string(), json!(true)))
                    .collect();
                reviewed(reg, t, own, month, 0, decided).await?;
                prepared(reg, t, own, form, month, 0).await?;
                let input = filing_of(reg, t, own, form, month, proof).await;
                file(reg, &t.ctx, input).await?;
                for d in &mut w.documents {
                    d.reported |= here.contains(&d.id);
                    d.corrected |= seen.contains(&d.id);
                }
                w.open += 1;
                let now = base::scalar(reg, &t.schema, versions).await;
                if !now.starts_with(&w.filed) {
                    return Err("filing one month changed another".into());
                }
                w.filed = now;
            }
            Event::File => {}
        }
        *world.lock().expect("world") = w.clone();

        let payload = built(reg, t, own, form, MONTHS[w.open]).await;
        let reported: BTreeSet<Uuid> = payload.documents.iter().map(|d| d.header_id).collect();
        let named = |code: &str| -> BTreeSet<Uuid> {
            payload
                .exceptions
                .iter()
                .filter(|e| e.code == code)
                .filter_map(|e| e.header_id)
                .collect()
        };
        if reported != w.included() {
            return Err(format!("{reported:?} is not {:?}", w.included()));
        }
        if named("reported_late") != w.late() {
            return Err(format!("late: {:?}", named("reported_late")));
        }
        if named("voided_after_filing") != w.cancelled() {
            return Err(format!("cancelled: {:?}", named("voided_after_filing")));
        }
        if !payload.tie_out.holds {
            return Err(format!("{:?} {:?}", payload.tie_out, payload.exceptions));
        }
        if base::scalar(reg, &t.schema, versions).await != w.filed {
            return Err("a filed version changed".into());
        }
        if let Some(last) = w.open.checked_sub(1) {
            let read = detail(reg, t, own, form, MONTHS[last], LATER).await;
            if read["conditions"]["stale"] != false {
                return Err(format!(
                    "{} no longer agrees: {}",
                    MONTHS[last], read["tie_out"]
                ));
            }
        }
        Ok(())
    });
}

// ---------------------------------------------------------------------------
// Settlement (slice 8)
// ---------------------------------------------------------------------------

/// The id of a chart account, made first when the chart has none.
async fn chart(reg: &DbRegistry, t: &Tenant, number: &str, kind: &str) -> Uuid {
    base::exec(
        reg,
        &t.schema,
        &format!(
            "INSERT INTO chart_of_accounts (account_number, account_name, account_type) \
             VALUES ('{number}', 'Account {number}', '{kind}') \
             ON CONFLICT (account_number) DO NOTHING"
        ),
    )
    .await;
    let id =
        format!("SELECT id::text AS v FROM chart_of_accounts WHERE account_number = '{number}'");
    uuid(&base::scalar(reg, &t.schema, &id).await)
}

/// The payment of a return whose tax was `cgst` and `sgst`, in cash.
fn payment(
    registration: Uuid,
    month: &str,
    bank: Uuid,
    proof: Uuid,
    (cgst, sgst): (i64, i64),
) -> Settle {
    Settle {
        registration_id: registration,
        period_start: month.into(),
        period_months: 1,
        payment_date: day("2026-07-20"),
        cash_account_id: Some(bank),
        challans: vec![Challan {
            cpin: "26070700000001".into(),
            ..Challan::default()
        }],
        evidence_ids: vec![proof],
        cash_paid: Heads {
            igst: Decimal::ZERO,
            cgst: Decimal::from(cgst),
            sgst: Decimal::from(sgst),
        },
        interest: Heads::default(),
        interest_account_id: None,
        late_fee: Heads::default(),
        late_fee_account_id: None,
        cess: Decimal::ZERO,
        difference_reason: String::new(),
    }
}

async fn settled(
    reg: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    input: Settle,
) -> Result<Json, String> {
    ended(settle::settle(reg, ctx, &key("settle"), input, day(LATER)).await)
}

/// The lines of a journal, `account debit credit`.
async fn journal(reg: &DbRegistry, t: &Tenant, id: &Json) -> Vec<String> {
    base::column(
        reg,
        &t.schema,
        &format!(
            "SELECT account_number || ' ' || debit_amount || ' ' || credit_amount AS v \
             FROM book_journal_lines WHERE journal_id = '{}' ORDER BY account_number, ordinal",
            id.as_str().expect("a journal")
        ),
    )
    .await
    .into_iter()
    .flatten()
    .collect()
}

/// Requirements 6.1 and 8.1 to 8.7 on real journals: nothing is settled before
/// it is filed, by someone holding one of the two capabilities, by an AI, into
/// a day no open period covers, twice, or for another amount without a reason;
/// a replay posts nothing new; the credit left over opens the next period; and
/// a settlement is taken back only by its mirror.
pub async fn a_settlement_clears_the_tax_and_carries_the_credit(reg: &DbRegistry, t: &Tenant) {
    base::activate_canonical_lane(reg, t).await;
    let own = uuid(&enable_determining_india(reg, t).await);
    let c = base::cast(reg, t).await;
    let form = ReturnForm::Gstr3b;
    let (june, july) = ("2026-06", "2026-07");
    let media = vault();
    let proof = evidence_of(reg, t, &media, "GST_CHALLAN", b"challan").await;
    let bank = chart(reg, t, "1010", "ASSET").await;
    issued(
        reg,
        t,
        DocumentKind::Invoice,
        c.same_state,
        &[(c.service_18, "1000.00000000")],
        "2026-06-15",
    )
    .await;
    // CGST 90 and SGST 90 of tax; credit of CGST 100 leaves 10 of it over.
    let mut decided = closing();
    decided["opening_credit"] = json!({"igst": "0", "cgst": "100", "sgst": "0"});
    reviewed(reg, t, own, june, 0, decided)
        .await
        .expect("review");
    prepared(reg, t, own, form, june, 0)
        .await
        .expect("prepared");
    let due = payment(own, june, bank, proof, (0, 90));
    assert_eq!(
        settled(reg, &t.ctx, due.clone()).await,
        Err("not_filed".to_string())
    );
    let input = filing_of(reg, t, own, form, june, proof).await;
    file(reg, &t.ctx, input).await.expect("filed");

    for (without, reason) in [
        ("workspace:write", "capability:entity:manage"),
        ("ledger:write", "capability:journal:post"),
        ("tax:write", "scope:tax:write"),
    ] {
        let mut narrow = t.tctx.clone();
        narrow.scopes.retain(|s| s != without);
        let ctx = authorization::resolve_rest(
            reg,
            &narrow,
            &authorization::RequestSelection {
                entity_id: Some(t.ctx.entity_id()),
                book_id: Some(t.book_id),
                correlation_id: None,
                causation_id: None,
            },
        )
        .await
        .expect("context");
        assert_eq!(
            settled(reg, &ctx, due.clone()).await,
            Err(reason.to_string())
        );
    }
    let mcp = mcp_context(reg, t).await;
    assert_eq!(
        settled(reg, &mcp, due.clone()).await,
        Err("person_required".to_string())
    );
    let mut wrong = due.clone();
    wrong.cash_paid.sgst = Decimal::from(80);
    assert_eq!(
        settled(reg, &t.ctx, wrong).await,
        Err("difference_reason_required".to_string())
    );
    let mut wrong = due.clone();
    wrong.payment_date = day("2027-01-10");
    assert!(settled(reg, &t.ctx, wrong).await.is_err(), "no open period");
    let mut wrong = due.clone();
    wrong.cash_account_id = Some(chart(reg, t, "5000", "EXPENSE").await);
    assert!(settled(reg, &t.ctx, wrong).await.is_err(), "not a bank");
    let rows = "SELECT count(*)::text AS v FROM tax_return_settlements";
    assert_eq!(count(reg, &t.schema, rows).await, 0);

    let journals = "SELECT count(*)::text AS v FROM book_journals";
    let before = count(reg, &t.schema, journals).await;
    let once = key("once");
    let done = sent_twice(reg, t, || {
        settle::settle(reg, &t.ctx, &once, due.clone(), day(LATER))
    })
    .await;
    assert_eq!(count(reg, &t.schema, journals).await, before + 1);
    assert_eq!(count(reg, &t.schema, rows).await, 1);
    let map: std::collections::HashMap<String, String> = serde_json::from_str(
        &base::scalar(
            reg,
            &t.schema,
            &format!(
                "SELECT account_map::text AS v FROM tenant_tax_registrations WHERE id = '{own}'"
            ),
        )
        .await,
    )
    .expect("map");
    let mut want = vec![
        format!("{} 90.0000 0.0000", map["CGST_PAYABLE"]),
        format!("{} 90.0000 0.0000", map["SGST_PAYABLE"]),
        format!("{} 0.0000 90.0000", map["CGST_INPUT"]),
        "1010 0.0000 90.0000".to_string(),
    ];
    want.sort();
    assert_eq!(journal(reg, t, &done["journal_id"]).await, want);
    assert_eq!(done["amounts"]["closing_carry"]["cgst"], "10.0000");
    assert_eq!(done["input_role_fallback"], false);
    assert_eq!(
        settled(reg, &t.ctx, due.clone()).await,
        Err("already_settled".to_string())
    );

    // The next period opens with what was left, and with the smaller of the
    // two when a person says otherwise.
    let opens = |payload: Payload| {
        let l = payload.liability.expect("table 6");
        (l.opening_credit.cgst, format!("{:?}", l.opening_source))
    };
    let payload = built(reg, t, own, form, july).await;
    assert!(payload
        .exceptions
        .iter()
        .any(|e| e.code == "credit_ledger_differs"));
    assert!(payload.tie_out.holds, "a settlement is no part of a return");
    assert_eq!(opens(payload), (Decimal::from(10), "Carried".to_string()));
    let recorded = json!({"opening_credit": {"igst": "0", "cgst": "25", "sgst": "0"}});
    reviewed(reg, t, own, july, 0, recorded)
        .await
        .expect("review");
    let payload = built(reg, t, own, form, july).await;
    assert_eq!(opens(payload), (Decimal::from(10), "Smaller".to_string()));
    let read = calendar(reg, t, "2026-06-01", "2026-06-01", LATER).await;
    assert_eq!(read["registrations"][0]["returns"][1]["status"], "SETTLED");

    // Take it back and record it again, with less paid and a reason.
    let settlement_id = uuid(done["settlement_id"].as_str().expect("id"));
    let back = |settlement_id: Uuid| Reverse {
        registration_id: own,
        period_start: june.into(),
        period_months: 1,
        settlement_id,
        reversal_date: day("2026-07-21"),
        reason: "Wrong amount".into(),
    };
    let undo = |id: Uuid| async move {
        ended(settle::reverse(reg, &t.ctx, &key("undo"), back(id), day(LATER)).await)
    };
    let undone = undo(settlement_id).await.expect("reversed");
    let mut mirror: Vec<String> = want
        .iter()
        .map(|line| {
            let parts: Vec<&str> = line.split(' ').collect();
            format!("{} {} {}", parts[0], parts[2], parts[1])
        })
        .collect();
    mirror.sort();
    assert_eq!(journal(reg, t, &undone["journal_id"]).await, mirror);
    assert_eq!(
        undo(settlement_id).await,
        Err("already_reversed".to_string())
    );
    let payload = built(reg, t, own, form, july).await;
    assert_eq!(opens(payload), (Decimal::from(25), "Recorded".to_string()));
    let mut less = due;
    less.cash_paid.sgst = Decimal::from(80);
    less.difference_reason = "Ten rupees are still owed".into();
    less.interest = Heads {
        sgst: Decimal::ONE,
        ..Heads::default()
    };
    less.interest_account_id = Some(chart(reg, t, "5900", "EXPENSE").await);
    let done = settled(reg, &t.ctx, less).await.expect("settled again");
    assert_eq!(done["difference"]["sgst"], "-10.0000");
    let lines = journal(reg, t, &done["journal_id"]).await;
    assert!(
        lines.contains(&"1010 0.0000 81.0000".to_string()),
        "{lines:?}"
    );
    assert!(
        lines.contains(&"5900 1.0000 0.0000".to_string()),
        "{lines:?}"
    );
    let read = detail(reg, t, own, form, june, LATER).await;
    assert_eq!(read["settlements"].as_array().map(Vec::len), Some(3));
    assert_eq!(
        read["settlement"]["amounts"]["cash_paid"]["sgst"],
        "80.0000"
    );
    assert_eq!(read["conditions"]["stale"], false);
}

// ---------------------------------------------------------------------------
// Several GSTINs
// ---------------------------------------------------------------------------

async fn new_series(reg: &DbRegistry, t: &Tenant, kind: DocumentKind, code: &str) -> Uuid {
    let made = documents::upsert_series(
        reg,
        &t.ctx,
        &key("series"),
        SeriesUpsertSpec {
            kind,
            code: code.into(),
            label: format!("{code} series"),
            prefix: format!("{code}-"),
            fiscal_profile: FiscalProfile::Strict,
            numbering_scope: NumberingScope::Continuous,
            next_number_start: 1,
            requires_approval: false,
            is_active: true,
        },
    )
    .await;
    let made = base::ended(made, |e| e.reason().to_string()).expect("series");
    uuid(made["series_id"].as_str().expect("series id"))
}

/// The tax codes and the registration of a document's lines.
async fn taxed_as(reg: &DbRegistry, t: &Tenant, header: Uuid) -> Vec<(String, String)> {
    base::typed_lines(reg, t, header)
        .await
        .iter()
        .map(|l| {
            let record = l.tax_determination.as_ref();
            let registration = record
                .and_then(|r| r["registration_id"].as_str())
                .unwrap_or_default();
            (l.tax_code.clone().unwrap_or_default(), registration.into())
        })
        .collect()
}

/// Part A of `several-gstins-and-late-credit.md` on real documents: a second
/// GSTIN brings its own codes and accounts and leaves the first one's alone;
/// each document is taxed, numbered, printed and reported under one of them;
/// nothing of one is used by the other.
pub async fn several_gstins_stay_apart(reg: &DbRegistry, t: &Tenant) {
    base::activate_canonical_lane(reg, t).await;
    let first = uuid(&enable_determining_india(reg, t).await);
    let first_codes = format!(
        "SELECT md5(string_agg(c::text, '|' ORDER BY c.code)) AS v FROM tax_codes c \
         WHERE registration_id = '{first}'"
    );
    let before = base::scalar(reg, &t.schema, &first_codes).await;
    let c = base::cast(reg, t).await;
    let on = "2026-06-15";
    let work = [(c.service_18, "1000.00000000")];

    // Enabling: once per GSTIN, and only for the same company.
    let karnataka = base::gstin_in("29");
    let second = second_registration(reg, t, "29").await;
    for (gstin, why) in [
        (base::HOME_GSTIN, "enabled already"),
        (karnataka.as_str(), "enabled already"),
        ("06AAACM5586C1ZL", "another company"),
    ] {
        assert!(enable_gstin(reg, t, gstin).await.is_err(), "{why}");
    }
    assert_eq!(base::scalar(reg, &t.schema, &first_codes).await, before);
    let own = "SELECT count(*)::text AS v FROM chart_of_accounts \
               WHERE account_number IN ('2110-29', '2120-29', '2130-29', '1410-29')";
    assert_eq!(count(reg, &t.schema, own).await, 4);

    // Nothing said: the first registration, as before.
    let sold = issued(reg, t, DocumentKind::Invoice, c.other_state, &work, on).await;
    assert_eq!(
        taxed_as(reg, t, sold).await,
        [("IGST18".to_string(), first.to_string())]
    );

    // The same sale from Karnataka is within the state. Its number series may
    // not be the first one's.
    let spec = |registration: Option<&str>, code: Option<&str>| {
        let line = base::tline(Some(c.service_18), code);
        let mut spec = base::tdraft(t, DocumentKind::Invoice, c.other_state, vec![line]);
        spec.tax.registration = registration.map(str::to_string);
        spec
    };
    let stated = second.to_string();
    let (header, version) = base::draft(reg, t, spec(Some(&stated), None)).await;
    let here = [("GST18-29".to_string(), stated.clone())];
    assert_eq!(taxed_as(reg, t, header).await, here);
    let issue = |header: Uuid, version: i64| async move {
        let done = documents::issue_document(
            reg,
            &t.ctx,
            &key("issue"),
            core_lib::finance::commercial::documents::types::IssueSpec {
                header_id: header,
                expected_version: version,
                series_id: None,
                book_id: Some(t.book_id),
                accounting_date: base::date(on),
                issue_date: None,
                approval_id: None,
                rate_version_id: None,
            },
        )
        .await;
        base::ended(done, |e| e.reason().to_string())
    };
    assert_eq!(
        issue(header, version).await,
        Err("series_of_another_registration".to_string())
    );
    let series = new_series(reg, t, DocumentKind::Invoice, "KA").await;
    let assign = |series_id: Uuid, registration_id: Option<Uuid>| async move {
        let input = AssignSeries {
            series_id,
            registration_id,
        };
        ended(several::assign_series(reg, &t.ctx, &key("assign"), input).await)
    };
    assign(series, Some(second)).await.expect("assigned");
    let used = "SELECT series_id::text AS v FROM commercial_document_series WHERE code = 'INV'";
    let used = uuid(&base::scalar(reg, &t.schema, used).await);
    assert_eq!(
        assign(used, Some(second)).await,
        Err("series_of_another_registration".to_string())
    );
    let done = issue(header, version)
        .await
        .expect("issued in its own series");
    assert_eq!(done["document_number"], "KA-1");

    // What it posted, froze and printed is Karnataka's.
    let facts = format!(
        "SELECT seller_gstin || ' ' || supply_type || ' ' || registration_id AS v \
         FROM commercial_document_gst_facts WHERE header_id = '{header}'"
    );
    assert_eq!(
        base::scalar(reg, &t.schema, &facts).await,
        format!("{karnataka} B2C {second}")
    );
    let printed = |header: Uuid| {
        format!(
            "SELECT facts->'seller'->>'tax_id' AS v FROM commercial_document_presentation \
             WHERE header_id = '{header}'"
        )
    };
    for (header, gstin) in [(header, karnataka.as_str()), (sold, base::HOME_GSTIN)] {
        assert_eq!(base::scalar(reg, &t.schema, &printed(header)).await, gstin);
    }
    let posted = "SELECT count(*)::text AS v FROM book_journal_lines \
                  WHERE account_number IN ('2110-29', '2120-29') AND credit_amount = 90";
    assert_eq!(count(reg, &t.schema, posted).await, 2);

    // A statement over both shows each; one over one of them shows that one,
    // and one with only a balance brought forward still says whose it is.
    let called = |number: String| (Some("GSTIN".to_string()), Some(number));
    let of = |party: Uuid, days: (&'static str, &'static str)| {
        base::statement_tax_id(reg, t, party, days)
    };
    let june = ("2026-06-01", "2026-06-30");
    let both = format!(
        "{} (Maharashtra), {karnataka} (Karnataka)",
        base::HOME_GSTIN
    );
    assert_eq!(of(c.other_state, june).await, called(both.clone()));
    let july = ("2026-07-01", "2026-07-31");
    assert_eq!(of(c.other_state, july).await, called(both));
    let mut only = base::tdraft(
        t,
        DocumentKind::Invoice,
        c.unregistered,
        vec![base::tline(Some(c.service_18), None)],
    );
    only.tax.registration = Some(stated.clone());
    only.series_id = Some(series);
    let (header_two, version_two) = base::draft(reg, t, only).await;
    issue(header_two, version_two).await.expect("issued");
    assert_eq!(of(c.unregistered, june).await, called(karnataka.clone()));

    // A series, and a typed code, each say whose document it is.
    let mut by_series = spec(None, None);
    by_series.series_id = Some(series);
    let (header, _) = base::draft(reg, t, by_series).await;
    assert_eq!(taxed_as(reg, t, header).await, here);
    let (header, _) = base::draft(reg, t, spec(None, Some("GST18-29"))).await;
    assert_eq!(taxed_as(reg, t, header).await, here);
    let ours = first.to_string();
    assert_eq!(
        base::draft_refusal(reg, t, spec(Some(&ours), Some("GST18-29"))).await,
        "tax_code_of_another_registration:1:GST18-29"
    );
    let gone = Uuid::new_v4().to_string();
    assert_eq!(
        base::draft_refusal(reg, t, spec(Some(&gone), None)).await,
        "tax_registration_not_active"
    );

    // Moving a draft moves the code a person picked with it.
    let mut picked = spec(Some(&stated), Some("GST5-29"));
    picked.lines[0].tax.reason = Some("Reduced rate for this service".into());
    let (header, version) = base::draft(reg, t, picked).await;
    let mut change = base::header_update(header, version);
    change.tax.registration = Some(ours.clone());
    base::update_draft(reg, t, change).await;
    assert_eq!(taxed_as(reg, t, header).await, [("GST5".to_string(), ours)]);

    // A credit note is its invoice's.
    let sale = "SELECT header_id::text AS v FROM commercial_headers_v2 \
                WHERE document_number = 'KA-1'";
    let sale = uuid(&base::scalar(reg, &t.schema, sale).await);
    let note = base::correct_on(reg, t, sale, on).await;
    let whose = format!(
        "SELECT registration_id::text AS v FROM commercial_document_gst_facts \
         WHERE header_id = '{note}'"
    );
    assert_eq!(base::scalar(reg, &t.schema, &whose).await, stated);
    assert_eq!(
        base::scalar(reg, &t.schema, &printed(note)).await,
        karnataka
    );

    // Each return holds its own documents and agrees with its own ledger.
    for (registration, want) in [(first, vec![sold]), (second, vec![sale, header_two, note])] {
        let payload = built(reg, t, registration, ReturnForm::Gstr3b, "2026-06").await;
        let mut found: Vec<Uuid> = payload.documents.iter().map(|d| d.header_id).collect();
        let mut want = want;
        found.sort();
        want.sort();
        assert_eq!(found, want);
        assert!(payload.tie_out.holds, "{:?}", payload.tie_out);
    }

    // The default is a person's choice.
    let input = RegistrationRef {
        registration_id: stated.clone(),
    };
    ended(several::set_default(reg, &t.ctx, &key("default"), input).await).expect("default");
    let (header, _) = base::draft(reg, t, spec(None, None)).await;
    assert_eq!(taxed_as(reg, t, header).await, here);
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
    base::activate_canonical_lane(reg, t).await;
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
    reviewed(
        reg,
        t,
        registration,
        "2026-06",
        0,
        json!({"sales_complete": true, "purchases_complete": true}),
    )
    .await
    .expect("review");
    let nil = prepared(reg, t, registration, ReturnForm::Gstr1, "2026-06", 0)
        .await
        .expect("prepared");
    assert_eq!(nil["nil"], true);
    let media = vault();
    let text = june_statement(base::HOME_GSTIN, &base::gstin_in("06"), &[]);
    let received = evidence_of(reg, t, &media, "GSTR2B_STATEMENT", text.as_bytes()).await;
    ended(
        statement::import(
            reg,
            &t.ctx,
            &key("2b"),
            statement::Import {
                registration_id: registration,
                period: "2026-06".into(),
                evidence_id: received,
                expected_version: 0,
            },
            Some(&media),
        )
        .await,
    )
    .expect("statement");
    let proof = evidence_of(reg, t, &media, "GST_ACKNOWLEDGMENT", b"arn").await;
    let form = ReturnForm::Gstr1;
    let input = filing_of(reg, t, registration, form, "2026-06", proof).await;
    file(reg, &t.ctx, input).await.expect("filed");
    let form = ReturnForm::Gstr3b;
    prepared(reg, t, registration, form, "2026-06", 0)
        .await
        .expect("prepared");
    let input = filing_of(reg, t, registration, form, "2026-06", proof).await;
    file(reg, &t.ctx, input).await.expect("filed");
    let mut nothing = payment(registration, "2026-06", proof, proof, (0, 0));
    nothing.cash_account_id = None;
    let done = settled(reg, &t.ctx, nothing).await.expect("settled");
    assert!(done["journal_id"].is_null(), "there was nothing to post");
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

// ---------------------------------------------------------------------------
// expense claims
// ---------------------------------------------------------------------------

/// `expense-credit` requirement 7 on real claims and files: one claim holds
/// receipts of a supplier. What the June statement lists is claimed in June and
/// what July lists in July, each once; the invoice that a bill also carries is
/// claimed by neither; and a receipt without the supplier's invoice is in no
/// comparison at all.
pub async fn a_claims_credit_is_claimed_like_a_bills(reg: &DbRegistry, t: &Tenant) {
    base::activate_canonical_lane(reg, t).await;
    let own = uuid(&enable_determining_india(reg, t).await);
    let c = base::cast(reg, t).await;
    base::employ(reg, t).await;
    let form = ReturnForm::Gstr3b;
    let (june, july, august) = ("2026-06", "2026-07", "2026-08");
    let their_gstin = base::gstin_in("06");
    let supplier = base::make_party(
        reg,
        t,
        "Gurgaon Supplies",
        Some("REGISTERED"),
        Some(&their_gstin),
        &[("BILLING", "IN", "Haryana")],
    )
    .await;
    let work = [(c.service_18, "1000.00000000")];
    let bill = registered_bill(reg, t, supplier, &work, "C/9", "2026-06-15").await;
    let what = PurchaseFacts {
        hsn_sac: Some("998314".into()),
        ..PurchaseFacts::default()
    };
    let receipt = |number: Option<&str>| {
        let invoice = number.map(base::invoice_of);
        base::claimed(Decimal::from(1180), Some("IGST18"), &what, invoice.as_ref())
    };
    let lines = [Some("c/1"), Some("C/2"), None, Some("C/9")].map(receipt);
    let claim = base::register_claim(reg, t, lines.into()).await;
    let claim = base::post_claim(reg, t, claim.expect("registered")).await;
    let claim = claim.expect("posted");

    let media = vault();
    let proof = evidence_of(reg, t, &media, "GST_ACKNOWLEDGMENT", b"arn").await;
    let import = |month: &'static str, rows: &'static [Reported]| {
        let (media, their_gstin) = (&media, &their_gstin);
        async move {
            let portal = format!("{}{}", &month[5..], &month[..4]);
            let text = statement_file(&portal, base::HOME_GSTIN, their_gstin, rows);
            let file = evidence_of(reg, t, media, "GSTR2B_STATEMENT", text.as_bytes()).await;
            let input = statement::Import {
                registration_id: own,
                period: month.into(),
                evidence_id: file,
                expected_version: 0,
            };
            ended(statement::import(reg, &t.ctx, &key("2b"), input, Some(media)).await)
                .expect("statement");
            let mut decided = attestation();
            decided["sales_complete"] = json!(true);
            decided["purchases_complete"] = json!(true);
            reviewed(reg, t, own, month, 0, decided)
                .await
                .expect("review");
        }
    };
    let file_month = |month: &'static str| async move {
        prepared(reg, t, own, form, month, 0)
            .await
            .expect("prepared");
        let input = filing_of(reg, t, own, form, month, proof).await;
        file(reg, &t.ctx, input).await.expect("filed");
    };
    let igst = |payload: &Payload| payload.credit.as_ref().expect("table 4").net().igst;
    // The supplier's number, the outcome and the credit of each part of it.
    let parts = |payload: &Payload| -> BTreeSet<(String, String, String)> {
        let rows = payload.reconciliation.iter();
        rows.filter(|r| r.header_id == Some(claim))
            .map(|r| {
                let number = r.reference.as_ref().map(|r| r.number.to_uppercase());
                let outcome = format!("{:?}", r.outcome);
                let claimed = core_lib::render::format_money(&r.claimed.igst);
                assert_eq!(r.gstin.as_deref(), Some(their_gstin.as_str()));
                (number.unwrap_or_default(), outcome, claimed)
            })
            .collect()
    };
    let want = |list: &[(&str, &str, &str)]| -> BTreeSet<(String, String, String)> {
        let owned = |(a, b, c): &(&str, &str, &str)| (a.to_string(), b.to_string(), c.to_string());
        list.iter().map(owned).collect()
    };

    import(june, &[("C/1", "1000", "180"), ("C/9", "1000", "180")]).await;
    let payload = built(reg, t, own, form, june).await;
    assert_eq!(igst(&payload), Decimal::from(180));
    assert_eq!(
        parts(&payload),
        want(&[
            ("C/1", "Matched", "180.0000"),
            ("C/2", "InBooksNotIn2b", "0.0000"),
            ("C/9", "InBooksNotIn2b", "0.0000"),
        ])
    );
    let twice: BTreeSet<Option<Uuid>> = payload
        .exceptions
        .iter()
        .filter(|e| e.code == "duplicate_supplier_reference")
        .map(|e| e.header_id)
        .collect();
    assert_eq!(twice, BTreeSet::from([Some(bill), Some(claim)]));
    assert!(!payload.is_blocked(), "{:?}", payload.exceptions);
    file_month(june).await;

    import(july, &[("C/2", "1000", "180")]).await;
    let payload = built(reg, t, own, form, july).await;
    assert_eq!(igst(&payload), Decimal::from(180));
    assert_eq!(
        parts(&payload),
        want(&[
            ("C/2", "Matched", "180.0000"),
            ("C/9", "WaitingForSupplier", "0.0000"),
        ])
    );
    file_month(july).await;

    import(august, &[]).await;
    let payload = built(reg, t, own, form, august).await;
    assert!(igst(&payload).is_zero());
    let left = want(&[("C/9", "WaitingForSupplier", "0.0000")]);
    assert_eq!(parts(&payload), left);
}

// ---------------------------------------------------------------------------
// the operator
// ---------------------------------------------------------------------------

/// The workspace's operator, with the worker lane its jobs run in.
struct Operator<'a> {
    reg: &'a Arc<DbRegistry>,
    t: &'a Tenant,
    automation: Uuid,
}

/// The owner with fewer scopes, as the lane resolves a run's person.
async fn narrowed(reg: &DbRegistry, t: &Tenant, scopes: &[&str]) -> ResolvedExecutionContext {
    let tctx = TenantContext {
        scopes: scopes.iter().map(|s| (*s).to_string()).collect(),
        ..t.tctx.clone()
    };
    act_gate::resolve_lane(reg, &tctx)
        .await
        .expect("lane")
        .unwrap_or_else(|refused| panic!("{refused:?}"))
}

async fn default_effect(reg: &DbRegistry, t: &Tenant, effect: PolicyEffect) {
    let set = NewPolicySet {
        name: "default".into(),
        description: None,
        default_effect: effect,
        rules: vec![],
        activate: true,
    };
    ended(workflow::upsert_policy_set(reg, &t.ctx, &key("policy"), set).await).expect("policy");
}

/// Register the operator and turn it on, as the owner.
async fn operator_on<'a>(reg: &'a Arc<DbRegistry>, t: &'a Tenant) -> Operator<'a> {
    let row = NewAutomation {
        name: "GST returns".into(),
        profile_id: "agent.tax_preparer".into(),
        worker_principal_id: None,
        book_id: None,
        schedule_kind: ScheduleKind::Daily,
        schedule: json!({"hour_utc": 3}),
        action_kind: ActionKind::AgentRun,
        action: json!({"trigger": Trigger::TaxReturnPrep.as_str(), "daily_cap": 10}),
        approval_mode: ApprovalMode::Required,
        max_runs: 400,
    };
    let made = |done: Result<Execution, automations::EnterpriseError>| {
        base::ended(done, |e| e.reason().to_string()).expect("the operator")["automation"].clone()
    };
    let row = made(automations::register_automation(reg, &t.ctx, &key("register"), &row).await);
    assert_eq!(row["state"], "NEEDS_REVIEW", "it starts off");
    let automation = uuid(row["automation_id"].as_str().expect("id"));
    let version = row["row_version"].as_i64().expect("version");
    let row = made(
        automations::activate_automation(reg, &t.ctx, &key("activate"), automation, version).await,
    );
    assert_eq!(row["state"], "ACTIVE");
    Operator { reg, t, automation }
}

impl Operator<'_> {
    async fn text(&self, sql: &str) -> String {
        base::scalar(self.reg, &self.t.schema, sql).await
    }

    async fn plan(&self, today: &str) -> operator::Plan {
        let person = narrowed(self.reg, self.t, &["ledger:read", "tax:read"]).await;
        operator::precheck(self.reg, &person, self.automation, day(today))
            .await
            .expect("a plan")
    }

    /// The return of one month the day's plan submits, if it does.
    async fn planned(&self, form: ReturnForm, month: &str, today: &str) -> Option<ReturnSubject> {
        let submit = self.plan(today).await.submit;
        submit
            .into_iter()
            .find(|of| of.form == form && of.period == period(month))
    }

    /// Queue one return and run the lane until its job is done. The scripted
    /// model says `briefing` if it is asked, and `None` is a workspace with no
    /// model. What the model was offered is returned: nothing, if never asked.
    async fn submit(
        &self,
        of: ReturnSubject,
        briefing: Option<&str>,
    ) -> (RunnerEngine, Vec<String>) {
        operator::submit(self.reg, &self.t.ctx, self.automation, vec![of])
            .await
            .expect("queued");
        self.pass(briefing).await
    }

    async fn pass(&self, briefing: Option<&str>) -> (RunnerEngine, Vec<String>) {
        let model = dsir::TestCompletionModel::new(vec![AssistantContent::text(
            briefing.unwrap_or_default(),
        )]);
        let lm = dsir::LM::builder()
            .base_url("http://127.0.0.1:9".to_string())
            .api_key("unused".to_string())
            .build()
            .await
            .expect("base lm")
            .with_client(dsir::LMClient::Test(model.clone()))
            .await
            .expect("scripted lm");
        let engine = || {
            let engine = RunnerEngine::new(Arc::clone(self.reg), None, Fanout::default());
            match briefing {
                Some(_) => engine.with_lm(lm.clone()),
                None => engine.with_lm_settings(Arc::new(|| None)),
            }
        };
        let settings = AgentRunSettings {
            concurrency: 1,
            tenant_concurrency: 1,
            drain_secs: 30,
        };
        let lane = AgentRuns::new(Arc::clone(self.reg), Arc::new(engine()), &settings);
        let spec = ClaimSpec {
            worker: "gst-returns".into(),
            limit: 1,
            lease_ms: 30_000,
            max_inflight: 1,
        };
        let report = lane
            .drive(self.reg, &self.t.ctx, &spec, &AtomicBool::new(false))
            .await
            .expect("a pass");
        assert_eq!(report.processed, 1, "{report:?}");
        let left = "SELECT count(*)::text AS v FROM jobs \
                    WHERE handler = 'agent.run' AND state = 'LEASED'";
        for _ in 0..800 {
            if self.text(left).await == "0" {
                let asked = model.last_request();
                let offered = asked.map(|r| r.tools.iter().map(|t| t.name.clone()).collect());
                return (engine(), offered.unwrap_or_default());
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        panic!("the job never ended");
    }

    /// The newest run's status, and the last thing it says.
    async fn last_run(&self) -> (String, String) {
        let newest = "(SELECT id FROM ai_runs WHERE trigger_kind = 'TAX_RETURN_PREP' \
                       ORDER BY started_at DESC, id DESC LIMIT 1)";
        let status = format!("SELECT status::text AS v FROM ai_runs WHERE id = {newest}");
        let said = format!(
            "SELECT COALESCE((SELECT content->>'text' FROM ai_messages \
                 WHERE run_id = {newest} AND role = 'assistant' \
                 ORDER BY created_at DESC LIMIT 1), '') AS v"
        );
        (self.text(&status).await, self.text(&said).await)
    }

    /// Decide what the newest run waits for, and let the lane carry on.
    async fn decide(&self, engine: &RunnerEngine, approve: bool) -> Vec<String> {
        let pending = "SELECT id::text AS v FROM ai_write_proposals WHERE status = 'pending'";
        let proposal = uuid(&self.text(pending).await);
        engine
            .resolve_proposal(&self.t.tctx, proposal, approve)
            .await
            .expect("decided");
        self.pass(Some("Two things need you.")).await.1
    }

    async fn versions(&self, form: ReturnForm, month: &str) -> i64 {
        let sql = format!(
            "SELECT count(*)::text AS v FROM tax_return_versions \
             WHERE form = '{}' AND period_start = '{month}'",
            form.as_str()
        );
        count(self.reg, &self.t.schema, &sql).await
    }

    /// The items of one return that are of a type and open.
    async fn open_items(&self, form: ReturnForm, month: &str, item: &str) -> i64 {
        let sql = format!(
            "SELECT count(*)::text AS v FROM work_items \
             WHERE item_type LIKE '{item}' AND status = 'OPEN' AND source_kind = 'tax_return' \
               AND source_id LIKE '%:{}:{month}:1'",
            form.as_str()
        );
        count(self.reg, &self.t.schema, &sql).await
    }
}

/// Property 22 (the database half): The operator's only write is a gated
/// preparation. Under "Review everything" nothing is prepared until a person
/// approves, and a preparation whose books moved meanwhile is refused; under an
/// ALLOW it is prepared at once and names the policy that allowed it; under a
/// DENY nothing is; each version is the automation's, raises one work item and
/// is explained by a model that is offered reads alone. The context it writes
/// with holds the capability of no other tax command. Reminders are raised once
/// and a filing resolves them.
/// Validates: Requirements 10.1 to 10.6, 10.8, 11.1, 11.3.
pub async fn p22_the_operator_prepares_under_the_policy(reg: &Arc<DbRegistry>, t: &Tenant) {
    base::activate_canonical_lane(reg, t).await;
    let own = uuid(&enable_determining_india(reg, t).await);
    let c = base::cast(reg, t).await;
    let (one, three) = (ReturnForm::Gstr1, ReturnForm::Gstr3b);
    let june = "2026-06";
    let invoice = || async {
        let work = [(c.service_18, "1000.00000000")];
        issued(
            reg,
            t,
            DocumentKind::Invoice,
            c.same_state,
            &work,
            "2026-06-15",
        )
        .await
    };
    invoice().await;
    default_effect(reg, t, PolicyEffect::RequireApproval).await;
    let op = operator_on(reg, t).await;

    // What it writes with can prepare a return, and nothing else about tax.
    let writes = narrowed(reg, t, &["ledger:read", "tax:read", "tax:write"]).await;
    assert!(writes.has_capability("report:export"));
    for other in [
        "tax.filing.preferences.save",
        "tax.return.review",
        "tax.gst.gstr2b.import",
        "tax.return.mark_filed",
        "tax.return.settle",
        "tax.return.settlement.reverse",
        "tax.registration.set_default",
        "tax.registration.assign_series",
        "tax.registration.enable",
    ] {
        let policy = authority::policy_for(other).expect("an authority row");
        assert!(!policy.capabilities.is_empty(), "{other}");
        assert!(
            policy
                .capabilities
                .iter()
                .all(|c| !writes.has_capability(c)),
            "{other}"
        );
    }

    // The day before GSTR-1 is due. GSTR-3B still waits for the statement.
    let plan = op.plan("2026-07-10").await;
    let first = op.planned(one, june, "2026-07-10").await;
    let first = first.expect("June's GSTR-1");
    assert_eq!(op.planned(three, june, "2026-07-10").await, None);
    for item in plan.reminders.iter().chain(&plan.reminders).cloned() {
        sweep::queue_for_review(reg, &t.ctx, item)
            .await
            .expect("a reminder");
    }
    assert_eq!(op.open_items(one, june, operator::ITEM_DUE).await, 1);
    assert_eq!(op.plan("2026-07-10").await.reminders, vec![]);

    // Held for a person, who approves it.
    let (engine, offered) = op.submit(first, Some("unused")).await;
    assert_eq!(offered, Vec::<String>::new(), "no model before a version");
    assert_eq!(op.last_run().await.0, "awaiting_approval");
    assert_eq!(op.versions(one, june).await, 0);
    assert_eq!(op.planned(one, june, "2026-07-10").await, None);
    let offered = op.decide(&engine, true).await;
    assert_eq!(
        op.last_run().await,
        ("completed".into(), "Two things need you.".into())
    );
    assert!(offered.iter().any(|n| n == "get_tax_return"), "{offered:?}");
    let reads: Vec<&str> = core_lib::copilot::tools::tool_specs()
        .iter()
        .filter(|s| s.effect == core_lib::copilot::conversations::types::ToolEffect::ReadOnly)
        .map(|s| s.name)
        .collect();
    assert!(
        offered.iter().all(|n| reads.contains(&n.as_str())),
        "{offered:?}"
    );
    let read = detail(reg, t, own, one, june, "2026-07-10").await;
    assert_eq!(read["version"]["version"], 1);
    assert_eq!(read["version"]["preparer_kind"], "AUTOMATION");
    assert_eq!(
        read["version"]["automation_id"],
        json!(op.automation.to_string())
    );
    assert_eq!(read["version"]["policy"], Json::Null, "a person approved");
    assert_eq!(op.open_items(one, june, operator::ITEM_READY).await, 1);
    let shown = op
        .text(
            "SELECT safe_parameters::text AS v FROM work_items \
             WHERE item_type = 'tax.return.ready'",
        )
        .await;
    let shown: Json = serde_json::from_str(&shown).expect("json");
    assert_eq!(shown["version"], 1);
    assert_eq!(shown["due_date"], "2026-07-11");
    assert_eq!(shown["blocking"], read["exception_counts"]["blocking"]);
    assert_eq!(shown["warnings"], read["exception_counts"]["warnings"]);

    // The books move, and the policy allows it now.
    assert_eq!(op.planned(one, june, "2026-07-10").await, None);
    invoice().await;
    default_effect(reg, t, PolicyEffect::Allow).await;
    let again = op.planned(one, june, "2026-07-10").await.expect("again");
    op.submit(again, Some("Nothing needs you.")).await;
    assert_eq!(
        op.last_run().await,
        ("completed".into(), "Nothing needs you.".into())
    );
    let read = detail(reg, t, own, one, june, "2026-07-10").await;
    assert_eq!(read["version"]["version"], 2);
    let decision = read["version"]["policy"]["decision_id"]
        .as_str()
        .expect("the decision that allowed it");
    let outcome =
        format!("SELECT outcome::text AS v FROM policy_decisions WHERE decision_id = '{decision}'");
    assert_eq!(op.text(&outcome).await, "ALLOW");
    assert_eq!(op.open_items(one, june, operator::ITEM_READY).await, 2);

    // With no model the version and its item are there, and the run says why
    // nobody explains them.
    let april = op.planned(one, "2026-04", "2026-07-10").await;
    op.submit(april.expect("April"), None).await;
    assert_eq!(op.last_run().await.0, "failed");
    let why = "SELECT error->>'code' AS v FROM ai_runs WHERE status = 'failed'";
    assert_eq!(op.text(why).await, "model_not_configured");
    assert_eq!(op.versions(one, "2026-04").await, 1);
    let ready = operator::ITEM_READY;
    assert_eq!(op.open_items(one, "2026-04", ready).await, 1);

    // Two submissions of one return are the most, whatever moves.
    invoice().await;
    assert_eq!(op.planned(one, june, "2026-07-10").await, None);

    // Refused by the policy: nothing is made and no model is asked.
    default_effect(reg, t, PolicyEffect::Deny).await;
    let may = op.planned(one, "2026-05", "2026-07-10").await.expect("May");
    let (_, offered) = op.submit(may, Some("unused")).await;
    assert_eq!(offered, Vec::<String>::new());
    let (status, said) = op.last_run().await;
    assert_eq!(status, "completed");
    assert!(said.contains("refused by workspace policy"), "{said}");
    assert_eq!(op.versions(one, "2026-05").await, 0);

    // The books move while it waits: the approval is stale.
    default_effect(reg, t, PolicyEffect::RequireApproval).await;
    let held = op.planned(three, june, "2026-07-16").await.expect("3B");
    let (engine, _) = op.submit(held, Some("unused")).await;
    invoice().await;
    let offered = op.decide(&engine, true).await;
    assert_eq!(offered, Vec::<String>::new());
    assert_eq!(op.last_run().await.0, "completed");
    assert_eq!(op.versions(three, june).await, 0);
    // It may be submitted once more; this time the person says no.
    let held = op.planned(three, june, "2026-07-16").await.expect("3B");
    let (engine, _) = op.submit(held, Some("unused")).await;
    assert_eq!(op.decide(&engine, false).await, Vec::<String>::new());
    assert_eq!(op.versions(three, june).await, 0);

    // Filing resolves what was raised, and the return is left alone.
    let proof = evidence_of(reg, t, &vault(), "GST_ACKNOWLEDGMENT", b"arn").await;
    reviewed(reg, t, own, june, 0, closing())
        .await
        .expect("review");
    prepared(reg, t, own, one, june, 2).await.expect("prepared");
    let filing = filing_of(reg, t, own, one, june, proof).await;
    file(reg, &t.ctx, filing).await.expect("filed");
    assert_eq!(op.open_items(one, june, "tax.return.%").await, 0);
    let later = op.plan("2026-07-12").await;
    let filed = |i: &str| i.contains(":GSTR1:2026-06:1");
    assert!(later.reminders.iter().all(|i| !filed(&i.dedupe_key)));
    assert_eq!(op.planned(one, june, "2026-07-12").await, None);

    // The daily job itself makes no run of its own.
    base::exec(
        reg,
        &t.schema,
        &format!(
            "UPDATE agent_automations SET next_due_at = now() - interval '1 minute', \
             row_version = row_version + 1 WHERE automation_id = '{}'",
            op.automation
        ),
    )
    .await;
    let due = automations::dispatch_due(reg, &t.ctx, 4)
        .await
        .expect("dispatched");
    assert_eq!(due.len(), 1);
    op.pass(Some("unused")).await;
    let days = "SELECT count(*)::text AS v FROM ai_runs WHERE trigger_subject ? 'date'";
    assert_eq!(op.text(days).await, "0");
    let done = "SELECT count(*)::text AS v FROM jobs \
                WHERE dedupe_key LIKE 'agent.run:daily:%' AND state = 'SUCCEEDED'";
    assert_eq!(op.text(done).await, "1");
}
