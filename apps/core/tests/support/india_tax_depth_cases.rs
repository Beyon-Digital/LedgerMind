//! Shared database cases for India tax depth (roadmap Phase 5d,
//! `.kiro/specs/india-tax-depth/`). Used by `tests/india_tax_depth_db.rs`
//! (any reachable Postgres) and by the container suite
//! (`tests-container/tests/india_tax_depth.rs`), so one body of assertions runs
//! against both. Every case takes a registry and a tenant whose schema already
//! holds the whole tenant template. The plumbing (tenants, drafts, issues, the
//! journal readers) is the Phase 5c suite's own.

use core_lib::db::DbRegistry;
use core_lib::finance::commands::uow::Execution;
use core_lib::finance::commercial::documents::types::{
    DocumentKind, DraftLineSpec, ItcOverrideSpec,
};
use core_lib::finance::commercial::master_data::{
    self as md, classification, CatalogClassifySpec, CatalogItemKind, CatalogItemSpec,
    MasterDataError,
};
use core_lib::tax::gst::ItcEligibility;
use proptest::prelude::*;
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseConnection, DatabaseTransaction, TransactionTrait};
use serde_json::{json, Value as Json};
use uuid::Uuid;

#[allow(dead_code)]
#[path = "tax_determination_cases.rs"]
mod base;

pub use base::{prepare_tenant, Tenant};

use base::{check, count, enable_determining_india, key, scalar};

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

/// How a master-data command ended: its result, or the reason it was refused.
fn ended(result: Result<Execution, MasterDataError>) -> Result<Json, String> {
    base::ended(result, |e| e.reason().to_string())
}

fn item_spec(
    sku: &str,
    kind: CatalogItemKind,
    hsn_sac: Option<&str>,
    tax_category: Option<&str>,
) -> CatalogItemSpec {
    CatalogItemSpec {
        sku: sku.into(),
        label: sku.into(),
        description: String::new(),
        item_kind: kind,
        uom: None,
        price: None,
        hsn_sac: hsn_sac.map(str::to_string),
        tax_category: tax_category.map(str::to_string),
    }
}

async fn upsert(reg: &DbRegistry, t: &Tenant, spec: CatalogItemSpec) -> Result<Json, String> {
    ended(md::upsert_catalog_item(reg, &t.ctx, &key("item"), spec).await)
}

fn classify_spec(item: Uuid, version: i64, hsn_sac: &str, category: &str) -> CatalogClassifySpec {
    CatalogClassifySpec {
        catalog_item_id: item,
        expected_version: version,
        hsn_sac: hsn_sac.into(),
        tax_category: category.into(),
        confidence: None,
        rationale: None,
    }
}

async fn classify(reg: &DbRegistry, t: &Tenant, spec: CatalogClassifySpec) -> Result<Json, String> {
    ended(md::classify_catalog_item(reg, &t.ctx, &key("classify"), spec).await)
}

fn id_of(out: &Json) -> Uuid {
    out["catalog_item_id"]
        .as_str()
        .expect("id")
        .parse()
        .expect("uuid")
}

async fn item_version(reg: &DbRegistry, t: &Tenant, item: Uuid) -> i64 {
    count(
        reg,
        &t.schema,
        &format!(
            "SELECT row_version::text AS v FROM catalog_items WHERE catalog_item_id = '{item}'"
        ),
    )
    .await
}

async fn history(reg: &DbRegistry, t: &Tenant, item: Uuid) -> Vec<Json> {
    let (_conn, tx) = begin(reg, t).await;
    let read = classification::history(&tx, t.ctx.entity_id(), item)
        .await
        .expect("history");
    tx.rollback().await.ok();
    read["entries"].as_array().expect("entries").clone()
}

// ---------------------------------------------------------------------------
// HSN/SAC classification (slice 2)
// ---------------------------------------------------------------------------

/// One write of the interleaving Property 5 generates.
#[derive(Debug, Clone)]
enum CodeWrite {
    /// `commercial.catalog.upsert` with a code and a category, each stated or
    /// left out (`None`) or cleared (`""`).
    Upsert(Option<&'static str>, Option<&'static str>),
    /// `commercial.catalog.classify`; `stale` sends an old version.
    Classify(&'static str, &'static str, bool),
}

fn code_write() -> impl Strategy<Value = CodeWrite> {
    let code = || prop::sample::select(vec!["", "8471", "847130", "8517"]);
    let category = || prop::sample::select(vec!["", "gst-5", "gst-18"]);
    prop_oneof![
        (
            proptest::option::of(code()),
            proptest::option::of(category())
        )
            .prop_map(|(c, k)| CodeWrite::Upsert(c, k)),
        (code(), category(), prop::bool::weighted(0.2))
            .prop_map(|(c, k, stale)| CodeWrite::Classify(c, k, stale)),
    ]
}

/// Property 5: Classification history covers both writers. After any
/// interleaving of upserts and classifications, the item's codes equal the last
/// history row's new values, there is one row per change and none for a write
/// that changes neither, each row starts from the row before it, and a stale
/// version changes nothing.
/// Validates: Requirements 2.4, 2.7, 2.8.
pub async fn p5_classification_history_covers_both_writers(reg: &DbRegistry, t: &Tenant) {
    enable_determining_india(reg, t).await;
    let serial = std::sync::atomic::AtomicUsize::new(0);
    let serial = &serial;
    check(
        100,
        proptest::collection::vec(code_write(), 1..=5),
        |writes| async move {
            let n = serial.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let sku = format!("P5-{n}");
            let out = upsert(reg, t, item_spec(&sku, CatalogItemKind::Good, None, None)).await?;
            let item = id_of(&out);
            let mut codes = (String::new(), String::new());
            let mut expected: Vec<(String, String, &str)> = Vec::new();
            for write in &writes {
                let before = codes.clone();
                let writer = match write {
                    CodeWrite::Upsert(code, category) => {
                        upsert(
                            reg,
                            t,
                            item_spec(&sku, CatalogItemKind::Good, *code, *category),
                        )
                        .await?;
                        if let Some(code) = code {
                            codes.0 = code.to_string();
                        }
                        if let Some(category) = category {
                            codes.1 = category.to_string();
                        }
                        "UPSERT"
                    }
                    CodeWrite::Classify(code, category, stale) => {
                        let version = item_version(reg, t, item).await;
                        let sent = if *stale { version + 1 } else { version };
                        let out = classify(reg, t, classify_spec(item, sent, code, category)).await;
                        if *stale {
                            if out.is_ok() {
                                return Err("a stale version was accepted".to_string());
                            }
                            if item_version(reg, t, item).await != version {
                                return Err("a refused write moved the version".to_string());
                            }
                        } else {
                            out?;
                            codes = (code.to_string(), category.to_string());
                        }
                        "CLASSIFY"
                    }
                };
                if codes != before {
                    expected.push((codes.0.clone(), codes.1.clone(), writer));
                }
            }
            let text = |v: &Json| v.as_str().unwrap_or("").to_string();
            let mut rows = history(reg, t, item).await;
            rows.reverse();
            let got: Vec<(String, String, String)> = rows
                .iter()
                .map(|r| {
                    (
                        text(&r["hsn_sac"]),
                        text(&r["tax_category"]),
                        text(&r["writer"]),
                    )
                })
                .collect();
            let want: Vec<(String, String, String)> = expected
                .iter()
                .map(|(c, k, w)| (c.clone(), k.clone(), w.to_string()))
                .collect();
            if got != want {
                return Err(format!("history {got:?}, expected {want:?}"));
            }
            let mut previous = (String::new(), String::new());
            for (i, row) in rows.iter().enumerate() {
                let from = (text(&row["prev_hsn_sac"]), text(&row["prev_tax_category"]));
                if from != previous || row["seq"] != json!(i + 1) || row["origin"] != "PERSON" {
                    return Err(format!("row {row} does not follow {previous:?}"));
                }
                previous = (text(&row["hsn_sac"]), text(&row["tax_category"]));
            }
            let stored = scalar(
                reg,
                &t.schema,
                &format!(
                    "SELECT COALESCE(hsn_sac, '') || '/' || COALESCE(tax_category, '') AS v \
                     FROM catalog_items WHERE catalog_item_id = '{item}'"
                ),
            )
            .await;
            if stored != format!("{}/{}", codes.0, codes.1) {
                return Err(format!("the item holds {stored}, expected {codes:?}"));
            }
            Ok(())
        },
    );

    // The history is append-only whoever asks.
    let (_conn, tx) = begin(reg, t).await;
    let update = tx
        .execute_unprepared("UPDATE catalog_item_classifications SET origin = 'MODEL'")
        .await;
    assert!(update.is_err(), "a history row was changed");
    tx.rollback().await.ok();
    let (_conn, tx) = begin(reg, t).await;
    let delete = tx
        .execute_unprepared("DELETE FROM catalog_item_classifications")
        .await;
    assert!(delete.is_err(), "a history row was removed");
    tx.rollback().await.ok();
}

/// The refusals of requirements 2.2, 2.4 and 2.5: each writes nothing.
pub async fn classification_refuses_what_it_cannot_stand_behind(reg: &DbRegistry, t: &Tenant) {
    enable_determining_india(reg, t).await;
    let goods = upsert(
        reg,
        t,
        item_spec("GOODS", CatalogItemKind::Good, Some("8471"), Some("gst-18")),
    )
    .await
    .expect("goods");
    let goods = id_of(&goods);
    let service = upsert(
        reg,
        t,
        item_spec("SVC", CatalogItemKind::Service, None, None),
    )
    .await
    .expect("service");
    let service = id_of(&service);
    let rows = "SELECT COUNT(*)::text AS v FROM catalog_item_classifications";
    let before = count(reg, &t.schema, rows).await;

    let version = item_version(reg, t, goods).await;
    for (item, code, category, reason) in [
        (goods, "998314", "gst-18", "sac_on_goods"),
        (goods, "7701", "gst-18", "hsn_heading_unknown"),
        (goods, "84713", "gst-18", "invalid_hsn_sac"),
        (goods, "8471", "gst-7", "tax_category_not_resolvable"),
        (service, "8471", "gst-18", "hsn_on_service"),
        (service, "9970", "gst-18", "sac_unknown"),
    ] {
        let version = item_version(reg, t, item).await;
        assert_eq!(
            classify(reg, t, classify_spec(item, version, code, category)).await,
            Err(reason.to_string()),
            "{code} {category}"
        );
    }
    let mut with_model_fields = classify_spec(goods, version, "8517", "gst-18");
    with_model_fields.confidence = Some("0.9".into());
    assert_eq!(
        classify(reg, t, with_model_fields).await,
        Err("model_fields_without_grant".to_string())
    );
    // The upsert applies the same check, and only when something changed.
    assert_eq!(
        upsert(
            reg,
            t,
            item_spec("GOODS", CatalogItemKind::Good, Some("998314"), None)
        )
        .await,
        Err("sac_on_goods".to_string())
    );
    assert_eq!(
        upsert(
            reg,
            t,
            item_spec("GOODS", CatalogItemKind::Service, None, None)
        )
        .await,
        Err("hsn_on_service".to_string()),
        "a goods code does not follow an item that becomes a service"
    );
    base::exec(
        reg,
        &t.schema,
        &format!("UPDATE catalog_items SET hsn_sac = '7701' WHERE catalog_item_id = '{goods}'"),
    )
    .await;
    upsert(
        reg,
        t,
        item_spec("GOODS", CatalogItemKind::Good, None, None),
    )
    .await
    .expect("a code stored before the dictionary does not stop a rename");
    assert_eq!(count(reg, &t.schema, rows).await, before);
}

/// Requirement 2.6 and the history read.
pub async fn unclassified_items_and_history_read_back(reg: &DbRegistry, t: &Tenant) {
    enable_determining_india(reg, t).await;
    let plain = id_of(
        &upsert(
            reg,
            t,
            item_spec("A-PLAIN", CatalogItemKind::Good, None, None),
        )
        .await
        .expect("item"),
    );
    let listed = |limit: usize| async move {
        let (_conn, tx) = begin(reg, t).await;
        let read = classification::unclassified_items(&tx, t.ctx.entity_id(), limit)
            .await
            .expect("read");
        tx.rollback().await.ok();
        read
    };
    let read = listed(100).await;
    assert_eq!(read["items"].as_array().expect("items").len(), 1);
    assert_eq!(read["items"][0]["catalog_item_id"], plain.to_string());
    assert_eq!(read["items"][0]["problem"], "not_classified");
    assert_eq!(read["truncated"], false);

    let version = item_version(reg, t, plain).await;
    let out = classify(reg, t, classify_spec(plain, version, "847130", "gst-18"))
        .await
        .expect("classified");
    assert_eq!(out["row_version"], json!(version + 1));
    assert!(listed(100).await["items"]
        .as_array()
        .expect("items")
        .is_empty());
    let rows = history(reg, t, plain).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["origin"], "PERSON");
    assert_eq!(rows[0]["approved_by_id"], t.tctx.user_id.to_string());
    assert!(rows[0]["description"].is_string());

    // A code the dictionary no longer accepts is listed with its reason.
    base::exec(
        reg,
        &t.schema,
        "UPDATE catalog_items SET hsn_sac = '7701' WHERE sku = 'A-PLAIN'; \
         UPDATE catalog_items SET hsn_sac = '9970' WHERE sku = 'ITEM-A'",
    )
    .await;
    let read = listed(1).await;
    assert_eq!(read["items"][0]["problem"], "hsn_heading_unknown");
    assert_eq!(read["truncated"], true);
}

// ---------------------------------------------------------------------------
// Input credit (slice 5)
// ---------------------------------------------------------------------------

/// Whose credit was decided how, per tax row: line ordinal, component,
/// eligibility, rule, overridden.
async fn credit_rows(reg: &DbRegistry, t: &Tenant, header: Uuid) -> Vec<String> {
    base::column(
        reg,
        &t.schema,
        &format!(
            "SELECT concat_ws(' ', l.ordinal, x.component_name, \
                    COALESCE(x.itc_eligibility, 'none'), COALESCE(x.itc_rule_key, '-'), \
                    x.itc_overridden) AS v \
             FROM commercial_line_taxes x JOIN commercial_lines_v2 l ON l.line_id = x.line_id \
             WHERE x.header_id = '{header}' ORDER BY l.ordinal, x.component_ordinal"
        ),
    )
    .await
    .into_iter()
    .map(|v| v.expect("row"))
    .collect()
}

/// `(account, debit, credit, eligibility)` of the tax lines a document posted.
async fn posted_tax(
    reg: &DbRegistry,
    t: &Tenant,
    header: Uuid,
) -> Vec<(String, Decimal, Decimal, String)> {
    base::journal_tax_lines(reg, t, header)
        .await
        .into_iter()
        .map(|l| {
            let tax = l.tax.expect("tax");
            let eligibility = tax["itc_eligibility"]
                .as_str()
                .unwrap_or("none")
                .to_string();
            (l.account, l.debit, l.credit, eligibility)
        })
        .collect()
}

/// `code: paid / not creditable` of every row of the tax report over the
/// posting month.
async fn reported_input(reg: &DbRegistry, t: &Tenant) -> Vec<String> {
    let (_conn, tx) = begin(reg, t).await;
    let report = core_lib::tax::tax_report_tx(
        &tx,
        &core_lib::accounting::ReportRange {
            start: Some("2026-06-01".into()),
            end: Some("2026-06-30".into()),
        },
        &core_lib::tax::TaxReportFilters {
            registration_id: None,
            jurisdiction: None,
        },
    )
    .await
    .expect("report");
    tx.rollback().await.ok();
    let total: Decimal = report
        .rows
        .iter()
        .map(|r| r.input_not_creditable.parse::<Decimal>().expect("money"))
        .sum();
    assert_eq!(
        report
            .total_input_not_creditable
            .parse::<Decimal>()
            .expect("money"),
        total
    );
    report
        .rows
        .iter()
        .map(|r| {
            format!(
                "{}: {} / {}",
                r.tax_code, r.tax_paid, r.input_not_creditable
            )
        })
        .collect()
}

/// Requirements 5.1 to 5.5 and 5.7 end to end. A bill for a car (blocked by
/// section 17(5)), goods whose HSN nobody recorded (a rule cannot be decided)
/// and a service nothing blocks: only the service's tax is a credit, the rest
/// is debited to the line's own account, the supplier is owed the same gross,
/// and the report separates the two. A debit note takes back exactly what the
/// bill claimed, and a person's override is posted, frozen with the rule it
/// replaced, and audited.
pub async fn tax_that_is_not_a_credit_becomes_cost(reg: &DbRegistry, t: &Tenant) {
    base::activate_canonical_lane(reg, t).await;
    enable_determining_india(reg, t).await;
    let c = base::cast(reg, t).await;
    let car = id_of(
        &upsert(
            reg,
            t,
            item_spec("CAR", CatalogItemKind::Good, Some("8703"), Some("gst-40")),
        )
        .await
        .expect("car"),
    );
    let bill_of =
        |lines: Vec<DraftLineSpec>| base::tdraft(t, DocumentKind::Bill, c.same_state, lines);

    let (bill, version) = base::draft(
        reg,
        t,
        bill_of(vec![
            base::tline(Some(car), None),
            base::tline(Some(c.goods_5), None),
            base::tline(Some(c.service_18), None),
        ]),
    )
    .await;
    let (_, view) = base::preview_of(reg, t, bill).await;
    assert_eq!(view.header["input_credit_checked"], json!(true));
    let lines = base::typed_lines(reg, t, bill).await;
    let previewed: Vec<&str> = lines
        .iter()
        .map(|l| {
            view.lines[&l.line_id.to_string()]["input_credit"]["eligibility"]
                .as_str()
                .expect("eligibility")
        })
        .collect();
    assert_eq!(previewed, ["INELIGIBLE", "UNREVIEWED", "ELIGIBLE"]);

    base::issue(reg, t, bill, version, None).await;
    assert_eq!(
        base::header_journal(reg, t, bill, "gross_total").await,
        "3630.0000",
        "the supplier is owed the tax whether or not it can be claimed"
    );
    assert_eq!(
        credit_rows(reg, t, bill).await,
        [
            "1 CGST INELIGIBLE motor-vehicles f",
            "1 SGST INELIGIBLE motor-vehicles f",
            "2 CGST UNREVIEWED - f",
            "2 SGST UNREVIEWED - f",
            "3 CGST ELIGIBLE - f",
            "3 SGST ELIGIBLE - f",
        ]
    );
    let journal = base::header_journal(reg, t, bill, "journal_id").await;
    let all = base::journal_lines(reg, t, &journal).await;
    let cost = all[1].account.clone();
    assert!(all[1].tax.is_none(), "the second line is the net side");
    let money = |v: i64| Decimal::from(v);
    let zero = Decimal::ZERO;
    let forward = vec![
        (cost.clone(), money(200), zero, "INELIGIBLE".to_string()),
        (cost.clone(), money(200), zero, "INELIGIBLE".to_string()),
        (cost.clone(), money(25), zero, "UNREVIEWED".to_string()),
        (cost.clone(), money(25), zero, "UNREVIEWED".to_string()),
        ("1410".to_string(), money(90), zero, "ELIGIBLE".to_string()),
        ("1420".to_string(), money(90), zero, "ELIGIBLE".to_string()),
    ];
    assert_eq!(posted_tax(reg, t, bill).await, forward);
    assert_eq!(
        reported_input(reg, t).await,
        [
            "GST18: 180.0000 / 0.0000",
            "GST40: 0.0000 / 400.0000",
            "GST5: 0.0000 / 50.0000",
        ]
    );

    // The debit note takes back what the bill did, line by line.
    let note = base::correct(reg, t, bill).await;
    assert_eq!(
        credit_rows(reg, t, note).await,
        credit_rows(reg, t, bill).await
    );
    let mirrored: Vec<_> = forward
        .iter()
        .map(|(account, dr, cr, e)| (account.clone(), *cr, *dr, e.clone()))
        .collect();
    assert_eq!(posted_tax(reg, t, note).await, mirrored);
    assert_eq!(
        reported_input(reg, t).await,
        [
            "GST18: 0.0000 / 0.0000",
            "GST40: 0.0000 / 0.0000",
            "GST5: 0.0000 / 0.0000",
        ]
    );

    // A person claims the car's tax, with a reason.
    let why = "The car is used to teach driving, section 17(5)(a)(C)";
    let mut line = base::tline(Some(car), None);
    line.tax.itc_override = Some(ItcOverrideSpec {
        outcome: ItcEligibility::Eligible,
        reason: Some(why.into()),
    });
    let mut short = line.clone();
    short.tax.itc_override.as_mut().expect("override").reason = Some("because".into());
    assert_eq!(
        base::draft_refusal(reg, t, bill_of(vec![short])).await,
        "itc_override_reason_required:1"
    );
    let (claimed, version) = base::draft(reg, t, bill_of(vec![line])).await;
    base::issue(reg, t, claimed, version, None).await;
    assert_eq!(
        credit_rows(reg, t, claimed).await,
        [
            "1 CGST ELIGIBLE motor-vehicles t",
            "1 SGST ELIGIBLE motor-vehicles t",
        ]
    );
    assert_eq!(
        posted_tax(reg, t, claimed).await,
        [
            ("1410".to_string(), money(200), zero, "ELIGIBLE".to_string()),
            ("1420".to_string(), money(200), zero, "ELIGIBLE".to_string()),
        ]
    );
    let snapshot = base::issued_snapshot(reg, t, claimed).await;
    assert_eq!(snapshot["lines"][0]["input_credit"]["override_reason"], why);
    let note = base::audit_note_of(
        reg,
        t,
        "commercial.document.issue",
        &format!("itc_issue:{claimed}"),
    )
    .await
    .expect("the override is audited at issue");
    assert_eq!(note[0]["rule_key"], "motor-vehicles");
    assert_eq!(note[0]["overridden"], json!(true));
}

/// Requirement 5.1's other half: under a pack version with no input-credit
/// rules nothing is decided, the bill posts as before and says it was not
/// checked, and an override that nothing could apply refuses the issue.
pub async fn an_older_pack_decides_no_input_credit(reg: &DbRegistry, t: &Tenant) {
    base::activate_canonical_lane(reg, t).await;
    base::enable_on_previous_revision(reg, t, &base::india_before_depth(), "IN", base::HOME_GSTIN)
        .await;
    let c = base::cast(reg, t).await;
    let line = base::tline(Some(c.service_18), None);
    let (bill, version) = base::draft(
        reg,
        t,
        base::tdraft(t, DocumentKind::Bill, c.same_state, vec![line.clone()]),
    )
    .await;
    let (_, view) = base::preview_of(reg, t, bill).await;
    assert_eq!(view.header["input_credit_checked"], json!(false));
    base::issue(reg, t, bill, version, None).await;
    assert_eq!(
        credit_rows(reg, t, bill).await,
        ["1 CGST none - f", "1 SGST none - f"]
    );
    assert!(base::issued_snapshot(reg, t, bill).await["lines"][0]
        .get("input_credit")
        .is_none());

    let mut stated = line;
    stated.tax.itc_override = Some(ItcOverrideSpec {
        outcome: ItcEligibility::Ineligible,
        reason: Some("Bought for private use".into()),
    });
    let (bill, version) = base::draft(
        reg,
        t,
        base::tdraft(t, DocumentKind::Bill, c.same_state, vec![stated]),
    )
    .await;
    assert_eq!(
        base::try_issue(reg, t, bill, version).await,
        Err("itc_override_requires_pack_upgrade:1".to_string())
    );
}

// ---------------------------------------------------------------------------
// Tenant isolation, one table for the whole spec
// ---------------------------------------------------------------------------

/// Property 24: Tenant isolation. No read or command of this spec returns or
/// changes another tenant's rows: asked by tenant B about tenant A's items, a
/// command is refused as not found, a read is empty, and every table of tenant
/// A holds exactly what it held.
/// Validates: Requirements 14.4.
pub async fn p24_tenant_isolation(reg: &DbRegistry, a: &Tenant, b: &Tenant) {
    enable_determining_india(reg, a).await;
    enable_determining_india(reg, b).await;
    let fingerprint = || async move {
        scalar(
            reg,
            &a.schema,
            "SELECT md5(COALESCE((SELECT string_agg(i::text, '|' ORDER BY i.sku) \
                                  FROM catalog_items i), '') || \
                        COALESCE((SELECT string_agg(c::text, '|' ORDER BY c.classification_id) \
                                  FROM catalog_item_classifications c), '')) AS v",
        )
        .await
    };
    let theirs = prop_oneof![
        Just(a.item_a),
        Just(a.item_b),
        any::<u128>().prop_map(Uuid::from_u128)
    ];
    check(100, theirs, |item| async move {
        let before = fingerprint().await;
        match classify(reg, b, classify_spec(item, 1, "998314", "gst-18")).await {
            Err(reason) if reason == format!("catalog_items:{item}") => {}
            other => return Err(format!("tenant B classified {item}: {other:?}")),
        }
        if !history(reg, b, item).await.is_empty() {
            return Err(format!("tenant B read the history of {item}"));
        }
        if fingerprint().await != before {
            return Err("tenant A changed".to_string());
        }
        Ok(())
    });
    // Even asked for A's entity, B's schema has nothing of A's to list.
    let (_conn, tx) = begin(reg, b).await;
    let read = classification::unclassified_items(&tx, a.ctx.entity_id(), 100)
        .await
        .expect("read");
    tx.rollback().await.ok();
    assert!(read["items"].as_array().expect("items").is_empty());
}
