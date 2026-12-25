//! Shared database cases for India tax depth (roadmap Phase 5d,
//! `.kiro/specs/india-tax-depth/`). Used by `tests/india_tax_depth_db.rs`
//! (any reachable Postgres) and by the container suite
//! (`tests-container/tests/india_tax_depth.rs`), so one body of assertions runs
//! against both. Every case takes a registry and a tenant whose schema already
//! holds the whole tenant template. The plumbing (tenants, drafts, issues, the
//! journal readers) is the Phase 5c suite's own.

use core_lib::db::DbRegistry;
use core_lib::finance::commands::error::CommandError;
use core_lib::finance::commands::uow::Execution;
use core_lib::finance::commercial::documents::gst_facts;
use core_lib::finance::commercial::documents::input_credit;
use core_lib::finance::commercial::documents::types::{
    CancelReplaceSpec, DocumentKind, DraftLineSpec, DraftSpec, IssueSpec, ItcOverrideSpec,
    TaxInputsSpec, WithholdingSpec,
};
use core_lib::finance::commercial::documents::withholding as doc_withholding;
use core_lib::finance::commercial::master_data::{
    self as md, classification, CatalogClassifySpec, CatalogItemKind, CatalogItemSpec,
    MasterDataError,
};
use core_lib::finance::copilot::{act_gate, presets, reach};
use core_lib::finance::expenses::service as expenses;
use core_lib::finance::expenses::types::{
    ClaimLineSpec, DecideSpec as DecideClaim, LinePreviewSpec, PaidBy, PostSpec as PostClaim,
    RegisterSpec as RegisterClaim, SubmitSpec as SubmitClaim,
};
use core_lib::finance::extensions::manifest::parse_manifest;
use core_lib::finance::extensions::service as ext;
use core_lib::finance::extensions::types::{
    ActivateSpec, ActivationScope, ConfigRowRef, RegisterSpec, ReviewConfigSpec, SuspendSpec,
};
use core_lib::finance::payables::service as payables;
use core_lib::finance::payables::PayableError;
use core_lib::finance::quick_entry::{
    self, CategorizeSpec, ExpensePreview, ExpenseSpec, LinePreview, PurchaseFacts,
};
use core_lib::finance::settlements::service as money;
use core_lib::finance::settlements::types::{PaymentChannel, PaymentTarget, RecordSpec};
use core_lib::finance::settlements::withholding::WithholdingInput;
use core_lib::finance::workflow::service as workflow;
use core_lib::finance::workflow::types::{NewPolicyRule, NewPolicySet, PolicyEffect};
use core_lib::tax::commands as tax_cmd;
use core_lib::tax::export;
use core_lib::tax::gst::ItcEligibility;
use core_lib::tax::gst_details::{self, SaveDetails};
use core_lib::tax::scheme::{self, CompositionCategory, SetScheme};
use core_lib::tax::store::{self, ExportOptions};
use core_lib::tax::withholding::{self, Certificate, DeducteeKind};
use core_lib::tax::EnableRequest;
use proptest::prelude::*;
use rust_decimal::{Decimal, RoundingStrategy};
use sea_orm::{ConnectionTrait, DatabaseConnection, DatabaseTransaction, TransactionTrait};
use serde_json::{json, Value as Json};
use uuid::Uuid;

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
// GST facts, seller details and units (slice 6)
// ---------------------------------------------------------------------------

/// How a tax configuration command ended.
fn configured(
    result: Result<Execution, core_lib::finance::commands::CommandError>,
) -> Result<Json, String> {
    base::ended(result, |e| e.reason().to_string())
}

fn seller(registration: &str, revision: i32, legal_name: &str) -> SaveDetails {
    SaveDetails {
        registration_id: registration.parse().expect("registration"),
        expected_revision: revision,
        legal_name: legal_name.into(),
        trade_name: None,
        address1: "12 Market Road".into(),
        address2: None,
        place: "Mumbai".into(),
        pincode: "400001".into(),
        state_code: "27".into(),
        phone: None,
        email: None,
        einvoice_applicable: true,
    }
}

async fn save_seller(reg: &DbRegistry, t: &Tenant, input: SaveDetails) -> Result<Json, String> {
    configured(gst_details::save_details(reg, &t.ctx, &key("details"), input).await)
}

async fn facts_of(reg: &DbRegistry, t: &Tenant, header: Uuid) -> Option<Json> {
    let (_conn, tx) = begin(reg, t).await;
    let facts = gst_facts::read(&tx, &t.ctx.entity_id(), &header)
        .await
        .expect("facts");
    tx.rollback().await.ok();
    facts
}

/// A good counted in `EA`, with the unit mapped to a GST code or not.
async fn stocked_good(reg: &DbRegistry, t: &Tenant, sku: &str, hsn: &str) -> Uuid {
    let mut spec = item_spec(sku, CatalogItemKind::Good, Some(hsn), Some("gst-18"));
    spec.uom = Some(
        core_lib::finance::commercial::master_data::types::UomInput {
            code: "EA".into(),
            label: "Each".into(),
            dimension: core_lib::finance::commercial::master_data::types::UomDimension::Count,
            base_ratio: None,
        },
    );
    id_of(&upsert(reg, t, spec).await.expect("good"))
}

async fn set_uqc(
    reg: &DbRegistry,
    t: &Tenant,
    uom: &str,
    version: i64,
    code: Option<&str>,
) -> Result<Json, String> {
    configured(
        gst_details::set_uqc(
            reg,
            &t.ctx,
            &key("uqc"),
            gst_details::SetUqc {
                uom_code: uom.into(),
                expected_version: version,
                gst_uqc: code.map(str::to_string),
            },
        )
        .await,
    )
}

/// Property 20: GST facts are frozen. Every document issued under the India
/// registration has one facts row whose line facts equal each line's HSN/SAC,
/// unit code and service flag at issue. Editing the item, the unit, the party
/// and the seller details afterwards changes no issued row, and the database
/// refuses to update or remove one.
/// Validates: Requirements 11.2, 11.3.
pub async fn p20_gst_facts_are_frozen(reg: &DbRegistry, t: &Tenant) {
    base::activate_canonical_lane(reg, t).await;
    let registration = enable_determining_india(reg, t).await;
    let c = base::cast(reg, t).await;
    let good = stocked_good(reg, t, "P20-GOOD", "8471").await;
    save_seller(reg, t, seller(&registration, 0, "Asha Traders"))
        .await
        .expect("details");
    let (registration, c) = (&registration, &c);
    check(
        100,
        (
            any::<bool>(),
            0usize..3,
            proptest::collection::vec(any::<bool>(), 1..=3),
            prop::sample::select(vec![None, Some("NOS"), Some("PCS")]),
            prop::sample::select(vec!["8471", "8517", "847130"]),
        ),
        |(bill, party, goods, uqc, hsn)| async move {
            // The masters as they are when the document issues.
            let unit = |col: &str| {
                format!("SELECT {col}::text AS v FROM units_of_measure WHERE uom_code = 'EA'")
            };
            let version = count(reg, &t.schema, &unit("row_version")).await;
            set_uqc(reg, t, "EA", version, uqc).await?;
            upsert(
                reg,
                t,
                item_spec("P20-GOOD", CatalogItemKind::Good, Some(hsn), Some("gst-18")),
            )
            .await?;
            // The upsert above names no unit, so the line does.
            let kind = if bill {
                DocumentKind::Bill
            } else {
                DocumentKind::Invoice
            };
            let party_id = [c.same_state, c.other_state, c.zone][party];
            let lines = goods
                .iter()
                .map(|is_good| {
                    let mut line =
                        base::tline(Some(if *is_good { good } else { c.service_18 }), None);
                    line.uom_code = is_good.then(|| "EA".to_string());
                    line
                })
                .collect();
            let (header, version) =
                base::draft(reg, t, base::tdraft(t, kind, party_id, lines)).await;
            if facts_of(reg, t, header).await.is_some() {
                return Err("a draft has facts".to_string());
            }
            base::issue(reg, t, header, version, None).await;
            let facts = facts_of(reg, t, header)
                .await
                .ok_or("an issued document has no facts")?;
            let line_facts = facts["line_facts"].as_array().ok_or("line facts")?;
            if line_facts.len() != goods.len() {
                return Err(format!("{} line facts for {goods:?}", line_facts.len()));
            }
            for (fact, is_good) in line_facts.iter().zip(&goods) {
                let want = if *is_good {
                    (json!(hsn), json!(uqc), json!(false))
                } else {
                    (json!("998314"), Json::Null, json!(true))
                };
                let got = (
                    fact["hsn_sac"].clone(),
                    fact["uqc"].clone(),
                    fact["is_service"].clone(),
                );
                if got != want {
                    return Err(format!("line fact {got:?}, expected {want:?}"));
                }
            }
            let supply = match (party, bill) {
                // Zero-rated under an undertaking, or not taxed at all.
                (2, _) => "SEZWOP",
                (0, _) => "B2B",
                _ => "B2C",
            };
            // Requirement 5 of the determination spec: a bill's place is home.
            let place = if bill || party == 0 { "27" } else { "29" };
            let checks = [
                ("supply_type", json!(supply)),
                ("place_of_supply", json!(place)),
                ("reverse_charge", json!(false)),
                ("document_title", json!("TAX_INVOICE")),
                ("seller_gstin", json!(base::HOME_GSTIN)),
                ("registration_id", json!(registration)),
                ("einvoice_applicable", json!(true)),
            ];
            for (key, want) in checks {
                if facts[key] != want {
                    return Err(format!("{key} is {}, expected {want}", facts[key]));
                }
            }

            // Whatever is edited now, the row stays as it was.
            base::exec(
                reg,
                &t.schema,
                &format!(
                    "UPDATE parties SET display_name = display_name || '.', \
                            row_version = row_version + 1 WHERE party_id = '{party_id}'; \
                     UPDATE units_of_measure SET gst_uqc = 'OTH', row_version = row_version + 1 \
                     WHERE uom_code = 'EA'"
                ),
            )
            .await;
            if facts_of(reg, t, header).await.as_ref() != Some(&facts) {
                return Err("an edit reached an issued document".to_string());
            }
            Ok(())
        },
    );

    for sql in [
        "UPDATE commercial_document_gst_facts SET reverse_charge = TRUE",
        "DELETE FROM commercial_document_gst_facts",
        "UPDATE tax_registration_details SET legal_name = 'x'",
        "DELETE FROM tax_registration_details",
    ] {
        let (_conn, tx) = begin(reg, t).await;
        assert!(tx.execute_unprepared(sql).await.is_err(), "{sql}");
        tx.rollback().await.ok();
    }
}

/// Requirement 11.1: seller details are whole revisions saved over the one the
/// person saw, for the state the GSTIN names; units take a code of the closed
/// list.
pub async fn seller_details_and_unit_codes_are_checked(reg: &DbRegistry, t: &Tenant) {
    let registration = enable_determining_india(reg, t).await;
    let first = save_seller(reg, t, seller(&registration, 0, "Asha Traders"))
        .await
        .expect("first");
    assert_eq!(first["revision"], 1);
    assert_eq!(
        save_seller(reg, t, seller(&registration, 0, "Asha Traders LLP")).await,
        Err(format!("tax_registration_details:{registration}")),
        "a stale revision is refused"
    );
    let mut elsewhere = seller(&registration, 1, "Asha Traders LLP");
    elsewhere.state_code = "29".into();
    assert_eq!(
        save_seller(reg, t, elsewhere).await,
        Err("state_code_mismatch:27".to_string())
    );
    save_seller(reg, t, seller(&registration, 1, "Asha Traders LLP"))
        .await
        .expect("second");
    let (_conn, tx) = begin(reg, t).await;
    let current = gst_details::current_details(&tx, &registration.parse().expect("registration"))
        .await
        .expect("read")
        .expect("details");
    tx.rollback().await.ok();
    assert_eq!(current["revision"], 2);
    assert_eq!(current["legal_name"], "Asha Traders LLP");

    stocked_good(reg, t, "UNIT-GOOD", "8471").await;
    assert_eq!(
        set_uqc(reg, t, "EA", 1, Some("EACH")).await,
        Err("gst_uqc_unknown".to_string())
    );
    assert!(set_uqc(reg, t, "EA", 9, Some("NOS")).await.is_err());
    let set = set_uqc(reg, t, "EA", 1, Some("NOS")).await.expect("mapped");
    assert_eq!(set["row_version"], 2);
    let cleared = set_uqc(reg, t, "EA", 2, None).await.expect("cleared");
    assert!(cleared["gst_uqc"].is_null());
}

// ---------------------------------------------------------------------------
// Composition scheme (slice 7)
// ---------------------------------------------------------------------------

/// The `n`th day of 2026, from 0, as `YYYY-MM-DD`.
fn day_of_2026(n: usize) -> String {
    let mut left = n;
    for (month, days) in [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
        .into_iter()
        .enumerate()
    {
        if left < days {
            return format!("2026-{:02}-{:02}", month + 1, left + 1);
        }
        left -= days;
    }
    panic!("day {n} is not in 2026")
}

async fn set_scheme(
    reg: &DbRegistry,
    t: &Tenant,
    registration: &str,
    category: Option<CompositionCategory>,
    from: &str,
) -> Result<Json, String> {
    configured(
        scheme::set_scheme(
            reg,
            &t.ctx,
            &key("scheme"),
            SetScheme {
                registration_id: registration.parse().expect("registration"),
                scheme: match category {
                    Some(_) => "COMPOSITION".into(),
                    None => "REGULAR".into(),
                },
                composition_category: category,
                effective_from: from.into(),
            },
        )
        .await,
    )
}

/// Draft a one-line document worked out for `on`.
async fn drafted_on(
    reg: &DbRegistry,
    t: &Tenant,
    kind: DocumentKind,
    party: Uuid,
    item: Uuid,
    on: &str,
) -> (Uuid, i64) {
    let mut spec = base::tdraft(t, kind, party, vec![base::tline(Some(item), None)]);
    spec.tax.tax_date = Some(base::date(on));
    base::draft(reg, t, spec).await
}

async fn try_issue_on(
    reg: &DbRegistry,
    t: &Tenant,
    header: Uuid,
    version: i64,
    on: &str,
) -> Result<Json, String> {
    base::ended(
        core_lib::finance::commercial::documents::service::issue_document(
            reg,
            &t.ctx,
            &key("issue"),
            IssueSpec {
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
        .await,
        |e| e.reason().to_string(),
    )
}

/// Property 11: Composition holds on every date. Day after day the scheme
/// changes or stays: a sale is issued under the scheme of its own day (a bill
/// of supply with no tax under composition), an inter-state sale under
/// composition is refused, a purchase under composition claims nothing, and a
/// change dated on or before the last issued document is refused.
/// Validates: Requirements 6.1, 6.2, 6.3.
pub async fn p11_composition_holds_on_every_date(reg: &DbRegistry, t: &Tenant) {
    base::activate_canonical_lane(reg, t).await;
    let registration = enable_determining_india(reg, t).await;
    let c = base::cast(reg, t).await;
    let state = std::sync::Mutex::new((0usize, None::<CompositionCategory>));
    let (registration, c, state) = (&registration, &c, &state);
    let change = prop_oneof![
        Just(None),
        Just(Some(None)),
        prop::sample::select(CompositionCategory::ALL.to_vec()).prop_map(|c| Some(Some(c))),
    ];
    check(
        100,
        (change, any::<bool>()),
        |(change, inter_state)| async move {
            // The day before this one is where the last case issued.
            let (last, mut scheme) = *state.lock().expect("state");
            let today = last + 1;
            let on = day_of_2026(today);
            if let Some(next) = change {
                if last > 0 {
                    let late = set_scheme(reg, t, registration, next, &day_of_2026(last)).await;
                    if late != Err("scheme_backdated".to_string()) {
                        return Err(format!("a change reached back over a document: {late:?}"));
                    }
                }
                set_scheme(reg, t, registration, next, &on).await?;
                scheme = next;
            }
            *state.lock().expect("state") = (today, scheme);

            let party = if inter_state {
                c.other_state
            } else {
                c.same_state
            };
            let (sale, version) =
                drafted_on(reg, t, DocumentKind::Invoice, party, c.service_18, &on).await;
            let issued = try_issue_on(reg, t, sale, version, &on).await;
            if scheme.is_some() && inter_state {
                if issued != Err("composition_inter_state".to_string()) {
                    return Err(format!("an inter-state sale under composition: {issued:?}"));
                }
            } else {
                issued?;
                let tax = base::header_journal(reg, t, sale, "tax_total").await;
                let title = facts_of(reg, t, sale).await.ok_or("facts")?["document_title"].clone();
                let want = match scheme {
                    Some(_) => ("0.0000", "BILL_OF_SUPPLY"),
                    None => ("180.0000", "TAX_INVOICE"),
                };
                if (tax.as_str(), title.as_str().unwrap_or_default()) != want {
                    return Err(format!("{on} {scheme:?}: tax {tax}, title {title}"));
                }
            }

            let (bill, version) =
                drafted_on(reg, t, DocumentKind::Bill, party, c.service_18, &on).await;
            try_issue_on(reg, t, bill, version, &on).await?;
            let want = if scheme.is_some() {
                "INELIGIBLE"
            } else {
                "ELIGIBLE"
            };
            let rows = credit_rows(reg, t, bill).await;
            if rows.is_empty() || rows.iter().any(|r| !r.contains(&format!(" {want} "))) {
                return Err(format!("{on} {scheme:?}: {rows:?}"));
            }
            Ok(())
        },
    );

    // The documents issued under composition are the quarter's turnover, and
    // the read adds them up exactly.
    let (_conn, tx) = begin(reg, t).await;
    let entity = t.ctx.entity_id();
    let id: Uuid = registration.parse().expect("registration");
    let owed = scheme::quarter_liability(&tx, &entity, &id, "2026-Q1")
        .await
        .expect("liability");
    tx.rollback().await.ok();
    let documents = count(
        reg,
        &t.schema,
        "SELECT COUNT(*)::text AS v FROM commercial_headers_v2 h \
         JOIN commercial_document_gst_facts f ON f.header_id = h.header_id \
         WHERE f.document_title = 'BILL_OF_SUPPLY' AND h.accounting_date <= '2026-03-31'",
    )
    .await;
    assert_eq!(owed["documents"], json!(documents));
    let turnover: Decimal = owed["categories"]
        .as_array()
        .expect("categories")
        .iter()
        .map(|c| {
            c["turnover"]
                .as_str()
                .expect("turnover")
                .parse::<Decimal>()
                .expect("money")
        })
        .sum();
    assert_eq!(turnover, Decimal::from(1000 * documents));
}

/// Requirement 6.1 under concurrency: a scheme change and an issue dated on its
/// first day run at once. Whichever commits first, no tax is charged by a
/// document the new scheme covers: either the change is refused because the
/// document exists, or the issue is refused because its code no longer applies.
pub async fn a_scheme_change_and_an_issue_never_both_win(reg: &DbRegistry, t: &Tenant) {
    base::activate_canonical_lane(reg, t).await;
    let registration = enable_determining_india(reg, t).await;
    let c = base::cast(reg, t).await;
    let mut changed = 0;
    for n in 0..12 {
        let on = day_of_2026(10 + n * 2);
        let (sale, version) = drafted_on(
            reg,
            t,
            DocumentKind::Invoice,
            c.same_state,
            c.service_18,
            &on,
        )
        .await;
        let (scheme, issued) = tokio::join!(
            set_scheme(
                reg,
                t,
                &registration,
                Some(CompositionCategory::Trader),
                &on
            ),
            try_issue_on(reg, t, sale, version, &on),
        );
        match (&scheme, &issued) {
            (Ok(_), Err(why)) => {
                assert!(why.starts_with("tax_determination_changed"), "{why}");
                changed += 1;
                set_scheme(reg, t, &registration, None, &day_of_2026(11 + n * 2))
                    .await
                    .expect("back to regular");
            }
            (Err(why), Ok(_)) => assert_eq!(why, "scheme_backdated"),
            other => panic!("both or neither won: {other:?}"),
        }
    }
    eprintln!("the scheme change won {changed} of 12 races");
}

/// The refusals of requirement 6.1 that no property generates.
pub async fn composition_needs_the_depth_pack_and_its_category(reg: &DbRegistry, t: &Tenant) {
    let older = base::enable_on_previous_revision(
        reg,
        t,
        &base::india_before_depth(),
        "IN",
        base::HOME_GSTIN,
    )
    .await;
    assert_eq!(
        set_scheme(
            reg,
            t,
            &older,
            Some(CompositionCategory::Trader),
            "2026-06-01"
        )
        .await,
        Err("scheme_requires_pack_upgrade".to_string())
    );
    for (scheme, category, reason) in [
        ("COMPOSITION", None, "composition_category_required"),
        (
            "REGULAR",
            Some(CompositionCategory::Trader),
            "composition_category_not_expected",
        ),
        ("NONE", None, "scheme_unknown"),
    ] {
        let refused = configured(
            scheme::set_scheme(
                reg,
                &t.ctx,
                &key("scheme"),
                SetScheme {
                    registration_id: older.parse().expect("registration"),
                    scheme: scheme.into(),
                    composition_category: category,
                    effective_from: "2026-06-01".into(),
                },
            )
            .await,
        );
        assert_eq!(refused, Err(reason.to_string()));
    }
}

// ---------------------------------------------------------------------------
// Withholding pack (slice 8)
// ---------------------------------------------------------------------------

/// A made-up withholding pack: no reviewed one is bundled.
fn sample_withholding() -> core_lib::tax::PackDescriptor {
    core_lib::tax::pack::parse_pack(include_str!("../fixtures/withholding-sample.json"))
        .expect("sample pack")
}

/// Put a pack in the entity's registry the way a person with `policy:manage`
/// does: register, review, suspend the version it replaces, activate.
async fn install_pack(
    reg: &DbRegistry,
    t: &Tenant,
    pack: &core_lib::tax::PackDescriptor,
    replaces: Option<&str>,
) {
    let manifest = store::export_manifest(
        pack,
        "IN",
        &ExportOptions {
            source_ref: "test:withholding-sample",
            source_label: "Test",
            accessed_on: "2026-12-25",
            reviewed: false,
        },
    )
    .expect("export");
    let parsed = parse_manifest(&manifest).expect("manifest");
    ext::register_pack(reg, &t.ctx, &key("w-register"), RegisterSpec { manifest })
        .await
        .expect("register");
    ext::review_config(
        reg,
        &t.ctx,
        &key("w-review"),
        ReviewConfigSpec {
            pack_id: parsed.pack_id.clone(),
            pack_version: parsed.version.clone(),
            rows: parsed
                .config_rows
                .iter()
                .map(|r| ConfigRowRef {
                    row_key: r.row_key.clone(),
                    effective_from: r.effective_from,
                })
                .collect(),
            reviewed_version: parsed.version.clone(),
        },
    )
    .await
    .expect("review");
    if let Some(version) = replaces {
        ext::suspend_pack(
            reg,
            &t.ctx,
            &key("w-suspend"),
            SuspendSpec {
                pack_id: parsed.pack_id.clone(),
                pack_version: version.to_string(),
                reason: "superseded".into(),
            },
        )
        .await
        .expect("suspend");
    }
    base::committed(
        ext::activate_pack(
            reg,
            &t.ctx,
            &key("w-activate"),
            ActivateSpec {
                pack_id: parsed.pack_id.clone(),
                pack_version: parsed.version.clone(),
                scope: ActivationScope::Production,
                as_of: chrono::Utc::now().date_naive(),
                reviewed_version: parsed.version.clone(),
                evidence_ref: None,
                provider_review: None,
            },
        )
        .await
        .expect("activate"),
        "activate",
    );
}

async fn enable_withholding_with(reg: &DbRegistry, t: &Tenant, tan: &str) -> Result<Json, String> {
    configured(
        tax_cmd::enable(
            reg,
            &t.ctx,
            &key("w-enable"),
            EnableRequest {
                pack_id: "in-tds".into(),
                jurisdiction: "IN".into(),
                registration_number: tan.into(),
                account_map: Default::default(),
            },
        )
        .await,
    )
}

/// The sample pack, installed and enabled. Returns the registration's id.
async fn enable_withholding(reg: &DbRegistry, t: &Tenant) -> String {
    install_pack(reg, t, &sample_withholding(), None).await;
    let out = enable_withholding_with(reg, t, "MUMA12345B")
        .await
        .expect("enable");
    out["registration"]["registration"]["id"]
        .as_str()
        .expect("id")
        .to_string()
}

async fn save_profile(
    reg: &DbRegistry,
    t: &Tenant,
    party: Uuid,
    revision: i32,
    kind: Option<DeducteeKind>,
    default_section: Option<&str>,
    certificates: Vec<Certificate>,
) -> Result<Json, String> {
    configured(
        withholding::party::save_profile(
            reg,
            &t.ctx,
            &key("profile"),
            withholding::party::SaveProfile {
                party_id: party,
                expected_revision: revision,
                deductee_kind_override: kind,
                default_section: default_section.map(str::to_string),
                certificates,
            },
        )
        .await,
    )
}

/// Property 13: Withholding registrations create no tax codes. Enabling the
/// pack, and upgrading it to a version with any other set of sections, creates
/// the role accounts and nothing in `tax_codes`; the sections are never offered
/// as a code, and the GST registration still determines alone.
/// Validates: Requirements 7.3, 7.4.
pub async fn p13_withholding_registrations_create_no_tax_codes(reg: &DbRegistry, t: &Tenant) {
    enable_determining_india(reg, t).await;
    let codes = "SELECT COALESCE(string_agg(code, ',' ORDER BY code), '') AS v FROM tax_codes";
    let before = scalar(reg, &t.schema, codes).await;
    install_pack(reg, t, &sample_withholding(), None).await;
    for tan in ["", "27AAPFU0939F1ZV", "MUM12345BB"] {
        let refused = enable_withholding_with(reg, t, tan).await;
        assert!(
            refused
                .as_ref()
                .is_err_and(|r| r.starts_with("registration_number:")),
            "{refused:?}"
        );
    }
    let out = enable_withholding_with(reg, t, " muma12345b ")
        .await
        .expect("enable");
    let registration = out["registration"]["registration"]["id"]
        .as_str()
        .expect("id")
        .to_string();
    assert_eq!(
        out["registration"]["registration"]["registration_number"],
        "MUMA12345B"
    );
    assert_eq!(out["registration"]["codes"], json!([]));
    assert_eq!(
        count(
            reg,
            &t.schema,
            "SELECT COUNT(*)::text AS v FROM chart_of_accounts \
             WHERE account_number IN ('2150', '2160', '1450', '1460')"
        )
        .await,
        4
    );
    assert_eq!(scalar(reg, &t.schema, codes).await, before);

    // A hundred later versions, each keeping some of the sections.
    let last = std::sync::Mutex::new((0usize, sample_withholding().version));
    let (registration, last, before) = (&registration, &last, &before);
    check(
        100,
        proptest::collection::vec(any::<bool>(), 3),
        |keep| async move {
            let (n, previous) = last.lock().expect("last").clone();
            let mut pack = sample_withholding();
            pack.version = format!("2026.1.{}", n + 1);
            let mut kept = keep.iter();
            pack.withholding_sections
                .retain(|_| *kept.next().unwrap_or(&true));
            install_pack(reg, t, &pack, Some(&previous)).await;
            *last.lock().expect("last") = (n + 1, pack.version.clone());
            let out = configured(
                tax_cmd::upgrade(
                    reg,
                    &t.ctx,
                    &key("w-upgrade"),
                    tax_cmd::RegistrationRef {
                        registration_id: registration.clone(),
                    },
                )
                .await,
            )?;
            if out["registration"]["codes"] != json!([]) {
                return Err(format!("the upgrade made codes: {out}"));
            }
            let after = scalar(reg, &t.schema, codes).await;
            if &after != before {
                return Err(format!("tax codes went from {before} to {after}"));
            }
            let (_conn, tx) = begin(reg, t).await;
            let read = withholding::party::sections(&tx, &t.ctx.entity_id(), "2026-06-15")
                .await
                .map_err(|e| e.reason().to_string())?;
            tx.rollback().await.ok();
            let listed = read["sections"].as_array().map(Vec::len);
            if listed != Some(keep.iter().filter(|k| **k).count()) {
                return Err(format!("{keep:?} lists {listed:?} sections"));
            }
            Ok(())
        },
    );

    // The GST registration is still the only one that determines a code.
    let c = base::cast(reg, t).await;
    let (sale, _) = base::draft(
        reg,
        t,
        base::tdraft(
            t,
            DocumentKind::Invoice,
            c.same_state,
            vec![base::tline(Some(c.service_18), None)],
        ),
    )
    .await;
    assert_eq!(
        base::typed_lines(reg, t, sale).await[0].tax_code.as_deref(),
        Some("GST18")
    );
}

/// Requirement 7.5: a profile is a whole revision over the one the person saw,
/// names sections the pack has, and states the payee kind its PAN would not.
pub async fn a_party_withholding_profile_is_kept_by_revision(reg: &DbRegistry, t: &Tenant) {
    let c = base::cast(reg, t).await;
    let party = c.same_state;
    let certificate = Certificate {
        number: "CERT-1".into(),
        section: "S1".into(),
        rate: "0.5".into(),
        valid_from: "2026-04-01".into(),
        valid_to: "2027-03-31".into(),
        amount_limit: "100000".into(),
    };
    assert_eq!(
        save_profile(reg, t, party, 0, None, Some("S1"), vec![]).await,
        Err("withholding_not_enabled".to_string())
    );
    enable_withholding(reg, t).await;
    assert_eq!(
        save_profile(reg, t, party, 0, None, Some("S9"), vec![]).await,
        Err("withholding_section_unknown:S9".to_string())
    );
    let first = save_profile(
        reg,
        t,
        party,
        0,
        None,
        Some("S1"),
        vec![certificate.clone()],
    )
    .await
    .expect("first");
    assert_eq!(first["revision"], 1);
    assert_eq!(
        save_profile(reg, t, party, 0, None, None, vec![]).await,
        Err(format!("party_withholding_profiles:{party}"))
    );
    let read = || async move {
        let (_conn, tx) = begin(reg, t).await;
        let read = withholding::party::profile(&tx, &t.ctx.entity_id(), &party)
            .await
            .expect("profile");
        tx.rollback().await.ok();
        read
    };
    let now = read().await;
    // The PAN inside `27AAPFU0939F1ZV` is a firm's.
    assert_eq!(now["has_pan"], true);
    assert_eq!(now["deductee_kind"], "OTHER");
    assert_eq!(now["deductee_kind_source"], "pan");
    assert_eq!(now["certificates"][0]["number"], "CERT-1");
    save_profile(
        reg,
        t,
        party,
        1,
        Some(DeducteeKind::IndividualHuf),
        None,
        vec![],
    )
    .await
    .expect("second");
    let now = read().await;
    assert_eq!(now["deductee_kind"], "INDIVIDUAL_HUF");
    assert_eq!(now["deductee_kind_source"], "profile");
    assert_eq!(now["revision"], 2);
    let (_conn, tx) = begin(reg, t).await;
    assert!(tx
        .execute_unprepared("DELETE FROM party_withholding_profiles")
        .await
        .is_err());
    tx.rollback().await.ok();
}

// ---------------------------------------------------------------------------
// Withholding on bills (slice 9)
// ---------------------------------------------------------------------------

/// A bill draft that names `section`, for one untaxed-by-GST-credit service at
/// `price` rupees.
fn tds_bill(
    t: &Tenant,
    party: Uuid,
    item: Uuid,
    price: i64,
    section: &str,
    catch_up_base: Option<&str>,
) -> DraftSpec {
    let mut line = base::tline(Some(item), None);
    line.unit_price = format!("{price}.00000000");
    let mut spec = base::tdraft(t, DocumentKind::Bill, party, vec![line]);
    spec.tax.inputs.withholding = Some(Some(WithholdingSpec::Section {
        section: section.into(),
        catch_up_base: catch_up_base.map(str::to_string),
    }));
    spec
}

/// `(outstanding, lifecycle)` of a bill's open item.
async fn owed(reg: &DbRegistry, t: &Tenant, header: Uuid) -> (Decimal, String) {
    let row = scalar(
        reg,
        &t.schema,
        &format!(
            "SELECT open_amount::text || ' ' || lifecycle AS v FROM ap_open_items \
             WHERE origin_header_id = '{header}'"
        ),
    )
    .await;
    let (amount, lifecycle) = row.split_once(' ').expect("row");
    (amount.parse().expect("money"), lifecycle.to_string())
}

/// Credits less debits posted to an account so far.
async fn balance(reg: &DbRegistry, t: &Tenant, account: &str) -> Decimal {
    scalar(
        reg,
        &t.schema,
        &format!(
            "SELECT COALESCE(SUM(credit_amount - debit_amount), 0)::text AS v \
             FROM book_journal_lines WHERE account_number = '{account}'"
        ),
    )
    .await
    .parse()
    .expect("balance")
}

async fn withheld_row(reg: &DbRegistry, t: &Tenant, header: Uuid) -> Json {
    let (_conn, tx) = begin(reg, t).await;
    let row = doc_withholding::read(&tx, &t.ctx.entity_id(), &header)
        .await
        .expect("read");
    tx.rollback().await.ok();
    row
}

fn payable(result: Result<Execution, PayableError>) -> Result<Json, String> {
    base::ended(result, |e| e.reason().to_string())
}

/// Property 15: Bill withholding keeps subledger and ledger equal. For any bill
/// that withholds, any number of generic attempts to reverse the allocation,
/// then a void or a cancel-and-replace, then the close: what the supplier is
/// owed is the gross less the tax and equals accounts payable; every generic
/// reverse is refused and changes nothing; after the void both accounts net to
/// zero for that bill and the item's residual is the gross; the close takes it
/// to zero. A replacement withholds again on its own.
/// Validates: Requirements 8.4, 8.5, 8.8.
pub async fn p15_bill_withholding_keeps_the_ledgers_equal(reg: &DbRegistry, t: &Tenant) {
    base::activate_canonical_lane(reg, t).await;
    enable_determining_india(reg, t).await;
    enable_withholding(reg, t).await;
    let c = base::cast(reg, t).await;
    let c = &c;
    check(
        100,
        (1i64..5_000_000, 0usize..3, any::<bool>(), any::<bool>()),
        |(price, attempts, replace, has_pan)| async move {
            let party = if has_pan { c.same_state } else { c.other_state };
            let ap = balance(reg, t, "2100").await;
            let tds = balance(reg, t, "2150").await;
            let (bill, version) =
                base::draft(reg, t, tds_bill(t, party, c.service_18, price, "S2", None)).await;
            base::issue(reg, t, bill, version, None).await;
            let money = |s: String| s.parse::<Decimal>().map_err(|e| format!("{s}: {e}"));
            let net = money(base::header_journal(reg, t, bill, "net_total").await)?;
            let gross = money(base::header_journal(reg, t, bill, "gross_total").await)?;
            let rate = Decimal::from(if has_pan { 10 } else { 20 });
            let withheld = (net * rate / Decimal::ONE_HUNDRED)
                .round_dp_with_strategy(0, RoundingStrategy::MidpointAwayFromZero);
            let row = withheld_row(reg, t, bill).await;
            if row["amount"].as_str().map(str::parse::<Decimal>) != Some(Ok(withheld)) {
                return Err(format!("withheld {row}, expected {withheld} on {net}"));
            }
            let steady =
                |what: &str, owed: (Decimal, String), ap_now: Decimal, tds_now: Decimal| {
                    if owed.0 != gross - withheld
                        || ap_now - ap != gross - withheld
                        || tds_now - tds != withheld
                    {
                        return Err(format!(
                            "{what}: owed {owed:?}, payable {}, TDS {}, gross {gross}, \
                         withheld {withheld}",
                            ap_now - ap,
                            tds_now - tds
                        ));
                    }
                    Ok(())
                };
            steady(
                "after issue",
                owed(reg, t, bill).await,
                balance(reg, t, "2100").await,
                balance(reg, t, "2150").await,
            )?;

            let allocation = base::column(
                reg,
                &t.schema,
                &format!(
                    "SELECT a.allocation_id::text AS v FROM ap_allocation_events a \
                     JOIN ap_open_items i ON i.open_item_id = a.open_item_id \
                     WHERE i.origin_header_id = '{bill}'"
                ),
            )
            .await;
            if allocation.len() != usize::from(!withheld.is_zero()) {
                return Err(format!("{} allocations", allocation.len()));
            }
            for id in allocation.into_iter().flatten() {
                let allocation_id: Uuid = id.parse().map_err(|_| "allocation id")?;
                for _ in 0..attempts {
                    let ours = payable(
                        payables::reverse_allocation(
                            reg,
                            &t.ctx,
                            &key("reverse"),
                            core_lib::finance::payables::types::ReverseSpec {
                                allocation_id,
                                book_id: t.book_id,
                                accounting_date: base::date(base::POST_DATE),
                            },
                        )
                        .await,
                    );
                    if ours != Err("withholding_irreversible".to_string()) {
                        return Err(format!("the payables reverse: {ours:?}"));
                    }
                    let theirs = base::ended(
                        core_lib::finance::settlements::service::reverse_allocation(
                            reg,
                            &t.ctx,
                            &key("reverse"),
                            core_lib::finance::settlements::types::ReverseSpec {
                                allocation_id,
                                book_id: t.book_id,
                                accounting_date: base::date(base::POST_DATE),
                            },
                        )
                        .await,
                        |e| e.reason().to_string(),
                    );
                    if theirs.is_ok() {
                        return Err("the payments reverse undid the withholding".to_string());
                    }
                }
            }
            steady(
                "after the attempts",
                owed(reg, t, bill).await,
                balance(reg, t, "2100").await,
                balance(reg, t, "2150").await,
            )?;

            let mut standing = (Decimal::ZERO, Decimal::ZERO);
            if replace {
                let version = base::header_version(reg, t, bill).await;
                let out = base::ended(
                    core_lib::finance::commercial::documents::service::cancel_replace(
                        reg,
                        &t.ctx,
                        &key("replace"),
                        CancelReplaceSpec {
                            original_document_id: bill,
                            expected_original_version: version,
                            void_reason: "wrong date".into(),
                            accounting_date: base::date(base::POST_DATE),
                            book_id: Some(t.book_id),
                            lines: None,
                            memo: None,
                            due_date: None,
                            approval_id: None,
                        },
                    )
                    .await,
                    |e| e.reason().to_string(),
                )?;
                let replacement: Uuid = scalar(
                    reg,
                    &t.schema,
                    &format!(
                        "SELECT corrected_by_header_id::text AS v FROM commercial_headers_v2 \
                         WHERE header_id = '{bill}'"
                    ),
                )
                .await
                .parse()
                .map_err(|_| format!("no replacement: {out}"))?;
                if owed(reg, t, replacement).await.0 != gross - withheld {
                    return Err("the replacement did not withhold".to_string());
                }
                standing = (gross - withheld, withheld);
            } else {
                base::void(reg, t, bill).await;
            }
            if owed(reg, t, bill).await.0 != gross {
                return Err(format!("the voided bill's residual is not {gross}"));
            }
            let left = (
                balance(reg, t, "2100").await - ap,
                balance(reg, t, "2150").await - tds,
            );
            if left != standing {
                return Err(format!("after the void {left:?}, expected {standing:?}"));
            }
            let item: Uuid = scalar(
                reg,
                &t.schema,
                &format!(
                    "SELECT open_item_id::text AS v FROM ap_open_items \
                     WHERE origin_header_id = '{bill}'"
                ),
            )
            .await
            .parse()
            .map_err(|_| "open item id")?;
            payable(
                payables::close(
                    reg,
                    &t.ctx,
                    &key("close"),
                    core_lib::finance::payables::types::CloseSpec {
                        open_item_id: item,
                        reason: "voided".into(),
                    },
                )
                .await,
            )?;
            if owed(reg, t, bill).await != (Decimal::ZERO, "CLOSED".to_string()) {
                return Err("the close left a residual".to_string());
            }
            Ok(())
        },
    );
}

/// Property 16: Replay withholds once. Issuing again with the same idempotency
/// key returns the first receipt and leaves one withholding row, one leg, one
/// settlement and one allocation.
/// Validates: Requirements 8.6.
pub async fn p16_replay_withholds_once(reg: &DbRegistry, t: &Tenant) {
    base::activate_canonical_lane(reg, t).await;
    enable_determining_india(reg, t).await;
    enable_withholding(reg, t).await;
    let c = base::cast(reg, t).await;
    let c = &c;
    let totals = || async move {
        scalar(
            reg,
            &t.schema,
            "SELECT concat_ws('/', \
                (SELECT COUNT(*) FROM commercial_document_withholdings), \
                (SELECT COUNT(*) FROM book_journals), \
                (SELECT COUNT(*) FROM ap_settlement_sources), \
                (SELECT COUNT(*) FROM ap_allocation_events)) AS v",
        )
        .await
    };
    check(
        100,
        (100i64..1_000_000, 1usize..=3),
        |(price, again)| async move {
            let (bill, version) = base::draft(
                reg,
                t,
                tds_bill(t, c.same_state, c.service_18, price, "S2", None),
            )
            .await;
            let spec = IssueSpec {
                header_id: bill,
                expected_version: version,
                series_id: None,
                book_id: Some(t.book_id),
                accounting_date: base::date(base::POST_DATE),
                issue_date: None,
                approval_id: None,
                rate_version_id: None,
            };
            let once = key("issue");
            let run = |spec: IssueSpec| {
                let once = once.clone();
                async move {
                    core_lib::finance::commercial::documents::service::issue_document(
                        reg, &t.ctx, &once, spec,
                    )
                    .await
                    .map_err(|e| e.reason().to_string())
                }
            };
            let first = match run(spec.clone()).await? {
                Execution::Committed { receipt, .. } => receipt,
                other => return Err(format!("first issue: {other:?}")),
            };
            let before = totals().await;
            for _ in 0..again {
                match run(spec.clone()).await? {
                    Execution::Replay { receipt, .. } if receipt.result == first.result => {}
                    other => return Err(format!("not the first receipt: {other:?}")),
                }
            }
            if totals().await != before {
                return Err(format!(
                    "a replay wrote: {before} became {}",
                    totals().await
                ));
            }
            Ok(())
        },
    );
}

/// Requirements 8.1 to 8.3 and 8.7 through a year of one supplier: small bills
/// leave zero rows, the bill that crosses the year's threshold suggests the
/// earlier base and withholds on it only once a person confirms it, a
/// certificate lowers the rate, and the refusals of a draft.
pub async fn thresholds_catch_up_and_certificates(reg: &DbRegistry, t: &Tenant) {
    base::activate_canonical_lane(reg, t).await;
    enable_determining_india(reg, t).await;
    let c = base::cast(reg, t).await;
    let party = c.same_state; // a firm: 7% under S1
    assert_eq!(
        base::draft_refusal(reg, t, tds_bill(t, party, c.service_18, 100, "S1", None)).await,
        "withholding_not_enabled"
    );
    enable_withholding(reg, t).await;
    let on = base::TAX_DATE;
    for (section, reason) in [
        ("S9", format!("withholding_section_not_in_force:S9:{on}")),
        ("C1", format!("withholding_section_not_in_force:C1:{on}")),
    ] {
        assert_eq!(
            base::draft_refusal(reg, t, tds_bill(t, party, c.service_18, 100, section, None)).await,
            reason
        );
    }
    let mut sale = tds_bill(t, party, c.service_18, 100, "S1", None);
    sale.kind = DocumentKind::Invoice;
    assert_eq!(
        base::draft_refusal(reg, t, sale).await,
        "withholding_on_bills_only"
    );

    // 3 x 4,000: each below 5,000 and the year below 20,000.
    for _ in 0..3 {
        let (bill, version) =
            base::draft(reg, t, tds_bill(t, party, c.service_18, 4000, "S1", None)).await;
        base::issue(reg, t, bill, version, None).await;
        let row = withheld_row(reg, t, bill).await;
        assert_eq!(row["amount"], "0.0000");
        assert_eq!(row["below_threshold"], true);
        assert!(row["journal_id"].is_null());
        assert_eq!(owed(reg, t, bill).await.0, Decimal::from(4720));
    }
    // A fourth of 9,000 takes the year to 21,000.
    let (bill, version) =
        base::draft(reg, t, tds_bill(t, party, c.service_18, 9000, "S1", None)).await;
    let (_, view) = base::preview_of(reg, t, bill).await;
    let preview = &view.header["withholding"];
    assert_eq!(preview["amount"], "630.0000");
    assert_eq!(preview["catch_up_suggestion"], "12000.0000");
    assert_eq!(
        preview["not_withheld_documents"].as_array().map(Vec::len),
        Some(3)
    );
    assert_eq!(preview["net_payable"], "9990.0000");
    // More than was left open is refused where the person sees it.
    let mut update = base::header_update(bill, version);
    update.tax.inputs.withholding = Some(Some(WithholdingSpec::Section {
        section: "S1".into(),
        catch_up_base: Some("12000.01".into()),
    }));
    base::update_draft(reg, t, update).await;
    let (_, view) = base::preview_of(reg, t, bill).await;
    assert_eq!(
        view.header["withholding"]["problem"],
        "catch_up_exceeds_not_withheld"
    );
    let version = base::header_version(reg, t, bill).await;
    let mut update = base::header_update(bill, version);
    update.tax.inputs.withholding = Some(Some(WithholdingSpec::Section {
        section: "S1".into(),
        catch_up_base: Some("12000".into()),
    }));
    base::update_draft(reg, t, update).await;
    let version = base::header_version(reg, t, bill).await;
    base::issue(reg, t, bill, version, None).await;
    let row = withheld_row(reg, t, bill).await;
    assert_eq!(row["amount"], "1470.0000", "7% of 21,000");
    assert_eq!(row["catch_up_base"], "12000.0000");
    assert_eq!(row["financial_year"], "2026-27");
    let year = || async move {
        let (_conn, tx) = begin(reg, t).await;
        let read = doc_withholding::year_read(&tx, &t.ctx.entity_id(), &party, "S1", "2026-27")
            .await
            .expect("year");
        tx.rollback().await.ok();
        read
    };
    let so_far = year().await;
    assert_eq!(so_far["base"], "21000.0000");
    assert_eq!(so_far["not_withheld_base"], "0.0000");
    assert_eq!(so_far["withheld"], "1470.0000");

    // A certificate with room for the whole base sets the rate; the next bill
    // no longer fits and pays the ordinary rate.
    save_profile(
        reg,
        t,
        party,
        0,
        None,
        None,
        vec![Certificate {
            number: "LOW-1".into(),
            section: "S1".into(),
            rate: "1".into(),
            valid_from: "2026-06-01".into(),
            valid_to: "2026-06-30".into(),
            amount_limit: "10000".into(),
        }],
    )
    .await
    .expect("profile");
    for (price, amount, source) in [
        (8000, "80.0000", "CERTIFICATE"),
        (3000, "210.0000", "DEDUCTEE_KIND"),
    ] {
        let (bill, version) =
            base::draft(reg, t, tds_bill(t, party, c.service_18, price, "S1", None)).await;
        base::issue(reg, t, bill, version, None).await;
        let row = withheld_row(reg, t, bill).await;
        assert_eq!(row["amount"], amount, "{price}");
        assert_eq!(row["rate_source"], source, "{price}");
    }

    // A bill that names no section is listed as not assessed; one that says
    // none applies, with a reason, is not.
    let mut plain = tds_bill(t, party, c.service_18, 700, "S1", None);
    plain.tax.inputs = TaxInputsSpec::default();
    let mut none = plain.clone();
    none.tax.inputs.withholding = Some(Some(WithholdingSpec::None {
        reason: Some("Reimbursement of travel cost".into()),
    }));
    for spec in [plain, none] {
        let (bill, version) = base::draft(reg, t, spec).await;
        base::issue(reg, t, bill, version, None).await;
    }
    let so_far = year().await;
    assert_eq!(so_far["not_assessed"].as_array().map(Vec::len), Some(1));
    assert_eq!(so_far["not_assessed"][0]["net_total"], "700.0000");
}

// ---------------------------------------------------------------------------
// Withholding on payments and receipts (slice 10)
// ---------------------------------------------------------------------------

/// A bank account and the two advance accounts, which the shared tenant does
/// not have. Returns the bank account's id.
async fn money_accounts(reg: &DbRegistry, t: &Tenant) -> Uuid {
    let entity = t.ctx.entity_id();
    let mut sql = String::from(
        "INSERT INTO chart_of_accounts \
         (account_number, account_name, account_type, current_balance, is_active) VALUES \
         ('1000','Operating bank','ASSET',0,true), \
         ('1500','Vendor advances','ASSET',0,true), \
         ('2200','Customer deposits','LIABILITY',0,true);",
    );
    for (role, number) in [("VENDOR_ADVANCE", "1500"), ("CUSTOMER_ADVANCE", "2200")] {
        sql.push_str(&format!(
            "INSERT INTO account_role_mappings \
             (account_role_mapping_id, entity_id, book_id, account_role, account_id) \
             SELECT '{}', '{entity}', '{}', '{role}', id FROM chart_of_accounts \
             WHERE account_number = '{number}';",
            Uuid::new_v4(),
            t.book_id
        ));
    }
    base::exec(reg, &t.schema, &sql).await;
    scalar(
        reg,
        &t.schema,
        "SELECT id::text AS v FROM chart_of_accounts WHERE account_number = '1000'",
    )
    .await
    .parse()
    .expect("bank account")
}

fn money_event(
    t: &Tenant,
    party: Uuid,
    bank: Uuid,
    amount: Decimal,
    targets: Vec<PaymentTarget>,
) -> RecordSpec {
    RecordSpec {
        source_ref: key("money"),
        amount,
        currency: "INR".into(),
        party_id: party,
        book_id: t.book_id,
        funding_account_id: bank,
        accounting_date: base::date(base::POST_DATE),
        channel: PaymentChannel::Manual,
        evidence_id: None,
        provider_source: None,
        beneficiary_id: None,
        targets,
    }
}

fn settled(
    result: Result<Execution, core_lib::finance::settlements::SettlementError>,
) -> Result<Json, String> {
    base::ended(result, |e| e.reason().to_string())
}

/// Pay a vendor on account under a section.
async fn advance(
    reg: &DbRegistry,
    t: &Tenant,
    party: Uuid,
    bank: Uuid,
    cash: Decimal,
    section: &str,
) -> Result<Json, String> {
    settled(
        money::record_payment_with_tax(
            reg,
            &t.ctx,
            &key("advance"),
            money_event(t, party, bank, cash, vec![]),
            Some(WithholdingInput {
                section: section.into(),
                withheld_amount: None,
                certificate_ref: None,
            }),
        )
        .await,
    )
}

async fn reverse_money(reg: &DbRegistry, t: &Tenant, payment: &str) -> Result<Json, String> {
    settled(
        core_lib::finance::settlements::corrections::service::reverse_payment(
            reg,
            &t.ctx,
            &key("reverse-payment"),
            core_lib::finance::settlements::corrections::types::PaymentReverseSpec {
                payment_id: payment.parse().expect("payment"),
                book_id: t.book_id,
                accounting_date: base::date(base::POST_DATE),
                reason: Some("bounced".into()),
                evidence_id: None,
            },
        )
        .await,
    )
}

/// Property 17: Customer TDS on receipts balances. For an invoice paid with any
/// split of cash and withheld tax, cash plus withheld equals what the invoice
/// was settled by, TDS receivable is debited exactly the withheld amount, more
/// than the invoice still owes is refused before anything is written, and the
/// generic reverse refuses the withheld part. Reversing the receipt undoes
/// both.
/// Validates: Requirements 9.3, 9.4, 9.6.
pub async fn p17_customer_tds_on_receipts_balances(reg: &DbRegistry, t: &Tenant) {
    base::activate_canonical_lane(reg, t).await;
    enable_determining_india(reg, t).await;
    enable_withholding(reg, t).await;
    let bank = money_accounts(reg, t).await;
    let c = base::cast(reg, t).await;
    let party = c.same_state;
    let item = c.service_18;
    check(
        100,
        (
            1_000i64..100_000_000,
            1i64..=9_999,
            1i64..=9_999,
            1i64..1_000_000,
        ),
        |(price, cash_share, tax_share, excess)| async move {
            let mut line = base::tline(Some(item), None);
            line.unit_price = format!("{}.{:04}0000", price / 10_000, price % 10_000);
            let (invoice, version) = base::draft(
                reg,
                t,
                base::tdraft(t, DocumentKind::Invoice, party, vec![line]),
            )
            .await;
            base::issue(reg, t, invoice, version, None).await;
            let row = |col: &str| {
                format!("SELECT {col}::text AS v FROM ar_open_items WHERE origin_header_id = '{invoice}'")
            };
            let id: Uuid = scalar(reg, &t.schema, &row("open_item_id"))
                .await
                .parse()
                .map_err(|_| "open item")?;
            let owed: Decimal = scalar(reg, &t.schema, &row("open_amount"))
                .await
                .parse()
                .map_err(|_| "open amount")?;
            let part = |of: Decimal, share: i64| {
                (of * Decimal::new(share, 4))
                    .round_dp(4)
                    .max(Decimal::new(1, 4))
            };
            let cash = part(owed, cash_share);
            let tax = part(owed - cash, tax_share);
            let spec = || {
                money_event(
                    t,
                    party,
                    bank,
                    cash,
                    vec![PaymentTarget {
                        open_item_id: id,
                        amount: cash,
                    }],
                )
            };
            let kept = |amount: Decimal| {
                Some(WithholdingInput {
                    section: "S2".into(),
                    withheld_amount: Some(amount),
                    certificate_ref: Some("16A/Q1".into()),
                })
            };
            let receivable = balance(reg, t, "1450").await;
            let control = balance(reg, t, "1200").await;

            let over = settled(
                money::record_receipt_with_tax(
                    reg,
                    &t.ctx,
                    &key("receipt"),
                    spec(),
                    kept(owed - cash + Decimal::new(excess, 4)),
                )
                .await,
            );
            if over != Err("receivables:withheld_exceeds_outstanding".to_string()) {
                return Err(format!("too much was taken: {over:?}"));
            }
            if balance(reg, t, "1450").await != receivable
                || scalar(reg, &t.schema, &row("open_amount")).await.parse() != Ok(owed)
            {
                return Err("a refused receipt left something behind".to_string());
            }

            let out = settled(
                money::record_receipt_with_tax(reg, &t.ctx, &key("receipt"), spec(), kept(tax))
                    .await,
            )?;
            if scalar(reg, &t.schema, &row("allocated_total"))
                .await
                .parse()
                != Ok(cash + tax)
            {
                return Err("cash and tax are not what settled the invoice".to_string());
            }
            let moved = (
                receivable - balance(reg, t, "1450").await,
                balance(reg, t, "1200").await - control,
            );
            if moved != (tax, cash + tax) {
                return Err(format!(
                    "posted {moved:?}, expected {tax} and {}",
                    cash + tax
                ));
            }

            let allocation: Uuid = scalar(
                reg,
                &t.schema,
                &format!(
                    "SELECT a.allocation_id::text AS v FROM ar_allocation_events a \
                     JOIN ar_settlement_sources s ON s.settlement_id = a.settlement_id \
                     WHERE a.open_item_id = '{id}' AND s.kind = 'WITHHOLDING'"
                ),
            )
            .await
            .parse()
            .map_err(|_| "allocation")?;
            let generic = base::ended(
                core_lib::finance::receivables::service::reverse_allocation(
                    reg,
                    &t.ctx,
                    &key("reverse"),
                    core_lib::finance::receivables::types::ReverseSpec {
                        allocation_id: allocation,
                        book_id: t.book_id,
                        accounting_date: base::date(base::POST_DATE),
                    },
                )
                .await,
                |e| e.reason().to_string(),
            );
            if generic != Err("withholding_irreversible".to_string()) {
                return Err(format!("the generic reverse: {generic:?}"));
            }

            reverse_money(reg, t, out["payment_id"].as_str().ok_or("payment id")?).await?;
            if scalar(reg, &t.schema, &row("open_amount")).await.parse() != Ok(owed)
                || balance(reg, t, "1450").await != receivable
                || balance(reg, t, "1200").await != control
            {
                return Err("the reversed receipt left something behind".to_string());
            }
            Ok(())
        },
    );
}

/// One step of the history Property 18 generates for one party and section.
#[derive(Debug, Clone)]
enum Step {
    Advance(i64),
    Bill(i64),
    /// Void the `n`th bill still standing.
    Void(usize),
    /// Reverse the `n`th advance still standing.
    Reverse(usize),
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        (100i64..100_000).prop_map(Step::Advance),
        (100i64..100_000).prop_map(Step::Bill),
        (0usize..4).prop_map(Step::Void),
        (0usize..4).prop_map(Step::Reverse),
    ]
}

/// Property 18: No base is withheld twice. For any sequence of advances, bills,
/// voids and payment reversals for one party and section: what bills use of an
/// advance stays between nothing and what it withheld, a reversed advance is
/// used by nothing, what is owed to the authority never exceeds the rate times
/// the base that stands (give or take the rounding of each document), and it
/// equals the TDS payable account.
/// Validates: Requirements 9.1, 9.2, 9.5.
pub async fn p18_no_base_is_withheld_twice(reg: &DbRegistry, t: &Tenant) {
    base::activate_canonical_lane(reg, t).await;
    enable_determining_india(reg, t).await;
    enable_withholding(reg, t).await;
    let bank = money_accounts(reg, t).await;
    let item = t.item_a;
    let serial = std::sync::atomic::AtomicUsize::new(0);
    let serial = &serial;
    check(
        100,
        proptest::collection::vec(step(), 1..=6),
        |steps| async move {
            let n = serial.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            // A new supplier each time, a firm by its PAN: 10% under S2.
            let party = base::make_party(
                reg,
                t,
                &format!("Supplier {n}"),
                Some("REGISTERED"),
                Some(base::HOME_GSTIN),
                &[],
            )
            .await;
            let payable = balance(reg, t, "2150").await;
            let mut bills: Vec<(Uuid, Decimal)> = Vec::new();
            let mut advances: Vec<(String, Decimal)> = Vec::new();
            for step in &steps {
                match step {
                    Step::Advance(cash) => {
                        let cash = Decimal::from(*cash);
                        let out = advance(reg, t, party, bank, cash, "S2").await?;
                        let tax: Decimal = out["withholding"]["amount"]
                            .as_str()
                            .ok_or("amount")?
                            .parse()
                            .map_err(|_| "amount")?;
                        let whole = cash + tax;
                        let exact = whole / Decimal::TEN;
                        if (tax - exact).abs() > Decimal::ONE {
                            return Err(format!("{tax} withheld on {whole}"));
                        }
                        let id = out["payment_id"].as_str().ok_or("payment id")?;
                        advances.push((id.to_string(), whole));
                    }
                    Step::Bill(price) => {
                        let (bill, version) =
                            base::draft(reg, t, tds_bill(t, party, item, *price, "S2", None)).await;
                        base::issue(reg, t, bill, version, None).await;
                        let row = withheld_row(reg, t, bill).await;
                        let part = |key: &str| -> Result<Decimal, String> {
                            row[key]
                                .as_str()
                                .and_then(|v| v.parse().ok())
                                .ok_or_else(|| format!("{key} in {row}"))
                        };
                        let whole = part("amount")? + part("advance_offset")?;
                        let gross: Decimal = base::header_journal(reg, t, bill, "gross_total")
                            .await
                            .parse()
                            .map_err(|_| "gross")?;
                        if owed(reg, t, bill).await.0 != gross - whole {
                            return Err(format!("bill {bill}: owed is not {gross} less {whole}"));
                        }
                        bills.push((bill, Decimal::from(*price)));
                    }
                    Step::Void(n) => {
                        if bills.is_empty() {
                            continue;
                        }
                        let (bill, _) = bills.remove(n % bills.len());
                        base::void(reg, t, bill).await;
                    }
                    Step::Reverse(n) => {
                        if advances.is_empty() {
                            continue;
                        }
                        let at = n % advances.len();
                        let used = scalar(
                            reg,
                            &t.schema,
                            &format!(
                                "SELECT COALESCE(SUM(CASE e.kind WHEN 'CONSUMED' THEN e.amount \
                                         ELSE -e.amount END), 0)::text AS v \
                                 FROM payment_withholding_events e \
                                 JOIN payment_withholdings w \
                                   ON w.payment_withholding_id = e.payment_withholding_id \
                                 WHERE w.payment_id = '{}'",
                                advances[at].0
                            ),
                        )
                        .await;
                        let used: Decimal = used.parse().map_err(|_| "used")?;
                        let out = reverse_money(reg, t, &advances[at].0).await;
                        if used.is_zero() {
                            out?;
                            advances.remove(at);
                        } else if out != Err("advance_withholding_consumed".to_string()) {
                            return Err(format!("an advance in use was reversed: {out:?}"));
                        }
                    }
                }

                let broken = scalar(
                    reg,
                    &t.schema,
                    &format!(
                        "SELECT COUNT(*)::text AS v FROM ( \
                           SELECT w.amount, \
                             COALESCE(SUM(CASE e.kind WHEN 'CONSUMED' THEN e.amount \
                                               WHEN 'RELEASED' THEN -e.amount END), 0) AS used, \
                             BOOL_OR(e.kind = 'REVERSED') AS reversed \
                           FROM payment_withholdings w \
                           LEFT JOIN payment_withholding_events e \
                             ON e.payment_withholding_id = w.payment_withholding_id \
                           WHERE w.party_id = '{party}' \
                           GROUP BY w.payment_withholding_id, w.amount) a \
                         WHERE used < 0 OR used > amount OR (reversed AND used <> 0)"
                    ),
                )
                .await;
                if broken != "0" {
                    return Err(format!("{broken} advances are used wrongly after {step:?}"));
                }
                // The base that stands: the bills, and the advances beyond them.
                let billed: Decimal = bills.iter().map(|b| b.1).sum();
                let advanced: Decimal = advances.iter().map(|a| a.1).sum();
                let live = balance(reg, t, "2150").await - payable;
                let documents = Decimal::from(bills.len() + advances.len());
                let most = (billed + advanced) / Decimal::TEN + documents;
                let least = billed.max(advanced) / Decimal::TEN - documents;
                if live > most || live < least {
                    return Err(format!(
                        "{live} withheld on {billed} billed and {advanced} advanced after {step:?}"
                    ));
                }
            }
            Ok(())
        },
    );
}

/// Requirement 9.2 with figures: an advance of 900 with 100 withheld covers the
/// tax of a bill of 1,000, so the bill withholds nothing itself and the
/// supplier is owed the bill less the tax already taken; voiding the bill gives
/// the advance its tax back for the next one.
pub async fn an_advances_tax_moves_to_the_bill(reg: &DbRegistry, t: &Tenant) {
    base::activate_canonical_lane(reg, t).await;
    enable_determining_india(reg, t).await;
    enable_withholding(reg, t).await;
    let bank = money_accounts(reg, t).await;
    let c = base::cast(reg, t).await;
    let party = c.same_state;
    let out = advance(reg, t, party, bank, Decimal::from(900), "S2")
        .await
        .expect("advance");
    assert_eq!(out["withholding"]["amount"], "100.0000");
    assert_eq!(out["withholding"]["base"], "1000.0000");
    assert_eq!(balance(reg, t, "1000").await, Decimal::from(900));
    assert_eq!(balance(reg, t, "1500").await, Decimal::from(-1000));
    assert_eq!(balance(reg, t, "2150").await, Decimal::from(100));

    let (bill, version) =
        base::draft(reg, t, tds_bill(t, party, c.service_18, 1000, "S2", None)).await;
    let (_, view) = base::preview_of(reg, t, bill).await;
    assert_eq!(view.header["withholding"]["advance_offset"], "100.0000");
    assert_eq!(view.header["withholding"]["amount"], "0.0000");
    base::issue(reg, t, bill, version, None).await;
    assert_eq!(owed(reg, t, bill).await.0, Decimal::from(1080));
    assert_eq!(balance(reg, t, "2150").await, Decimal::from(100));
    assert_eq!(balance(reg, t, "1500").await, Decimal::from(-900));
    let payment = out["payment_id"].as_str().expect("payment id");
    assert_eq!(
        reverse_money(reg, t, payment).await,
        Err("advance_withholding_consumed".to_string())
    );

    base::void(reg, t, bill).await;
    assert_eq!(balance(reg, t, "1500").await, Decimal::from(-1000));
    let (next, version) =
        base::draft(reg, t, tds_bill(t, party, c.service_18, 500, "S2", None)).await;
    base::issue(reg, t, next, version, None).await;
    let row = withheld_row(reg, t, next).await;
    assert_eq!(row["advance_offset"], "50.0000");
    assert_eq!(row["amount"], "0.0000");

    // The refusals of a payment that names a section.
    let target = PaymentTarget {
        open_item_id: Uuid::new_v4(),
        amount: Decimal::ONE,
    };
    let refused = settled(
        money::record_payment_with_tax(
            reg,
            &t.ctx,
            &key("payment"),
            money_event(t, party, bank, Decimal::ONE, vec![target]),
            Some(WithholdingInput {
                section: "S2".into(),
                withheld_amount: None,
                certificate_ref: None,
            }),
        )
        .await,
    );
    assert_eq!(refused, Err("withholding_on_bill_payment".to_string()));
    let refused = advance(reg, t, party, bank, Decimal::from(10), "C1").await;
    assert_eq!(
        refused,
        Err(format!(
            "documents:withholding_section_not_in_force:C1:{}",
            base::POST_DATE
        ))
    );
}

// ---------------------------------------------------------------------------
// TCS on invoices (slice 11)
// ---------------------------------------------------------------------------

/// Property 19: TCS raises what the customer owes, exactly. For any invoice
/// that collects, the open item and the due schedule are the gross and the
/// collection together, the leg balances and carries no `tax` object, the
/// invoice's own gross is the calculator's, and voiding it leaves accounts
/// receivable and TCS payable where they were.
/// Validates: Requirements 10.1, 10.2.
pub async fn p19_tcs_raises_what_the_customer_owes(reg: &DbRegistry, t: &Tenant) {
    base::activate_canonical_lane(reg, t).await;
    enable_determining_india(reg, t).await;
    enable_withholding(reg, t).await;
    let c = base::cast(reg, t).await;
    let c = &c;
    check(
        100,
        (1i64..500_000_000, any::<bool>()),
        |(price, has_pan)| async move {
            let party = if has_pan { c.same_state } else { c.other_state };
            let receivable = balance(reg, t, "1200").await;
            let payable = balance(reg, t, "2160").await;
            let mut line = base::tline(Some(c.service_18), None);
            line.unit_price = format!("{}.{:04}0000", price / 10_000, price % 10_000);
            let mut spec = base::tdraft(t, DocumentKind::Invoice, party, vec![line]);
            spec.tax.inputs.collection = Some(Some("C1".into()));
            let (invoice, version) = base::draft(reg, t, spec).await;
            let (calc, view) = base::preview_of(reg, t, invoice).await;
            base::issue(reg, t, invoice, version, None).await;
            let money = |s: String| s.parse::<Decimal>().map_err(|e| format!("{s}: {e}"));
            let gross = money(base::header_journal(reg, t, invoice, "gross_total").await)?;
            if gross != calc.gross_total {
                return Err(format!("the invoice's gross became {gross}"));
            }
            let rate = Decimal::from(if has_pan { 2 } else { 4 });
            let collected = (gross * rate / Decimal::ONE_HUNDRED)
                .round_dp_with_strategy(0, RoundingStrategy::MidpointAwayFromZero);
            let row = withheld_row(reg, t, invoice).await;
            let stated = |v: &Json| v.as_str().and_then(|v| v.parse::<Decimal>().ok());
            if stated(&row["amount"]) != Some(collected)
                || stated(&view.header["collection"]["amount"]) != Some(collected)
                || row["direction"] != "COLLECT"
            {
                return Err(format!("collected {row}, expected {collected}"));
            }
            for sql in [
                format!(
                    "SELECT original_amount::text AS v FROM ar_open_items \
                     WHERE origin_header_id = '{invoice}'"
                ),
                format!(
                    "SELECT amount::text AS v FROM commercial_document_schedules \
                     WHERE header_id = '{invoice}'"
                ),
            ] {
                let owed = money(scalar(reg, &t.schema, &sql).await)?;
                if owed != gross + collected {
                    return Err(format!("{owed} is due, expected {gross} and {collected}"));
                }
            }
            if let Some(journal) = row["journal_id"].as_str() {
                let leg = base::journal_lines(reg, t, journal).await;
                let debit: Decimal = leg.iter().map(|l| l.debit).sum();
                let credit: Decimal = leg.iter().map(|l| l.credit).sum();
                if debit != collected || credit != collected || leg.iter().any(|l| l.tax.is_some())
                {
                    return Err(format!("the leg is {debit} against {credit}"));
                }
            } else if !collected.is_zero() {
                return Err("nothing was posted".to_string());
            }
            base::void(reg, t, invoice).await;
            if balance(reg, t, "1200").await != receivable
                || balance(reg, t, "2160").await != payable
            {
                return Err("the void left something behind".to_string());
            }
            Ok(())
        },
    );
    let mut bill = base::tdraft(
        t,
        DocumentKind::Bill,
        c.same_state,
        vec![base::tline(Some(c.service_18), None)],
    );
    bill.tax.inputs.collection = Some(Some("C1".into()));
    assert_eq!(
        base::draft_refusal(reg, t, bill).await,
        "collection_on_invoices_only"
    );
}

/// Property 28: The customer is asked for what is due. For any invoice, with or
/// without income tax collected, the total a customer sees in the document and
/// its email, the amount the payment page asks for and the open item are the
/// same to two decimals, and the statement closes on what every invoice is owed.
/// Validates: Requirements 10.4, ADR-0019.
pub async fn p28_the_customer_is_asked_for_what_is_due(reg: &DbRegistry, t: &Tenant) {
    use core_lib::finance::documents_out::{load, message, pay, statement, view::StatementView};
    use core_lib::render::format_money_printed;
    base::activate_canonical_lane(reg, t).await;
    enable_determining_india(reg, t).await;
    enable_withholding(reg, t).await;
    let c = base::cast(reg, t).await;
    let party = c.same_state;
    let item = c.service_18;
    check(
        100,
        (
            proptest::collection::vec((1i64..90_000_000, 1u32..40), 1..=4),
            any::<bool>(),
        ),
        |(rows, collects)| async move {
            let lines = rows
                .iter()
                .map(|(price, quantity)| {
                    let mut line = base::tline(Some(item), None);
                    line.quantity = format!("{quantity}.00000000");
                    line.unit_price = format!("{}.{:04}0000", price / 10_000, price % 10_000);
                    line
                })
                .collect();
            let mut spec = base::tdraft(t, DocumentKind::Invoice, party, lines);
            if collects {
                spec.tax.inputs.collection = Some(Some("C1".into()));
            }
            let (invoice, version) = base::draft(reg, t, spec).await;
            base::issue(reg, t, invoice, version, None).await;
            let owed: Decimal = scalar(
                reg,
                &t.schema,
                &format!(
                    "SELECT open_amount::text AS v FROM ar_open_items \
                     WHERE origin_header_id = '{invoice}'"
                ),
            )
            .await
            .parse()
            .map_err(|_| "open amount")?;
            let due = format_money_printed(&owed, "INR");
            let (_conn, tx) = begin(reg, t).await;
            let entity = t.ctx.entity_id();
            let seen = load::document(&tx, &entity, &invoice)
                .await
                .map_err(|e| e.reason().to_string())?;
            let asked = pay::request(&tx, &entity, &invoice, &seen)
                .await
                .map_err(|e| e.to_string())?;
            tx.rollback().await.ok();
            if seen.total != due {
                return Err(format!("{} is shown and {due} is due", seen.total));
            }
            if !message::document(&seen)
                .html
                .contains(&format!("INR {due}"))
            {
                return Err(format!("the email does not ask for {due}"));
            }
            if asked["state"] == "OPEN" && asked["amount_due"] != json!(due) {
                return Err(format!("the page asks for {}", asked["amount_due"]));
            }
            let named = seen.taxes.iter().any(|n| n.label.starts_with("TCS "));
            let collected = withheld_row(reg, t, invoice).await["amount"]
                .as_str()
                .is_some_and(|a| a != "0.0000");
            if named != collected {
                return Err(format!("collected {collected}, shown {named}"));
            }
            Ok(())
        },
    );
    let prepared = base::ended(
        statement::prepare(
            reg,
            &t.ctx,
            &key("statement"),
            statement::PrepareSpec {
                party_id: party,
                from: base::date(base::POST_DATE),
                to: base::date(base::POST_DATE),
            },
        )
        .await,
        |e| e.reason().to_string(),
    )
    .expect("statement");
    let id: Uuid = prepared["statement_id"]
        .as_str()
        .expect("id")
        .parse()
        .expect("statement id");
    let (_conn, tx) = begin(reg, t).await;
    let stored = load::statement_payload(&tx, &t.ctx.entity_id(), &id)
        .await
        .expect("stored");
    tx.rollback().await.ok();
    let owed: Decimal = scalar(
        reg,
        &t.schema,
        &format!(
            "SELECT SUM(open_amount)::text AS v FROM ar_open_items WHERE party_id = '{party}'"
        ),
    )
    .await
    .parse()
    .expect("owed");
    let seen = StatementView::build(&stored["payload"]).expect("statement view");
    assert_eq!(seen.sections[0].closing, format_money_printed(&owed, "INR"));
    assert!(seen.sections[0]
        .lines
        .iter()
        .any(|l| l.detail.starts_with("Tax collected at source")));
}

// ---------------------------------------------------------------------------
// E-invoice and e-way bill exports (slices 12 and 13)
// ---------------------------------------------------------------------------

async fn einvoice_of(reg: &DbRegistry, t: &Tenant, header: Uuid) -> Json {
    let (_conn, tx) = begin(reg, t).await;
    let out = export::load::einvoice(&tx, &t.ctx.entity_id(), &header)
        .await
        .expect("export");
    tx.rollback().await.ok();
    out
}

async fn ewaybill_of(reg: &DbRegistry, t: &Tenant, header: Uuid) -> Json {
    let transport = serde_json::from_value(json!({
        "mode": "ROAD",
        "distance_km": 90,
        "vehicle_no": "MH01AB1234",
    }))
    .expect("transport");
    let (_conn, tx) = begin(reg, t).await;
    let out = export::load::ewaybill(&tx, &t.ctx.entity_id(), &[header], &transport)
        .await
        .expect("export");
    tx.rollback().await.ok();
    out
}

/// Property 27: E-invoice export is deterministic. Exporting an issued document
/// twice, before and after its party, items, units and the seller details are
/// edited, gives the same bytes and digest, and the e-way bill of the same
/// document does too. The payload's total is the ledger gross.
/// Validates: Requirements 12.4.
pub async fn p27_exports_are_deterministic(reg: &DbRegistry, t: &Tenant) {
    base::activate_canonical_lane(reg, t).await;
    let registration = enable_determining_india(reg, t).await;
    let buyer = base::make_party(
        reg,
        t,
        "Mumbai Traders",
        Some("REGISTERED"),
        Some(base::HOME_GSTIN),
        &[("BILLING", "IN", "Maharashtra")],
    )
    .await;
    let good = stocked_good(reg, t, "P27-GOOD", "8471").await;
    set_uqc(reg, t, "EA", 1, Some("NOS"))
        .await
        .expect("unit code");
    let service = t.item_a;
    let registration = &registration;
    let revision = std::sync::atomic::AtomicI32::new(0);
    let revision = &revision;
    check(
        100,
        (
            proptest::collection::vec((any::<bool>(), 1u32..50, 1i64..50_000_000), 0..=3),
            1i64..50_000_000,
        ),
        |(more, first)| async move {
            // The masters as they stand before the document issues.
            let next = revision.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            save_seller(reg, t, seller(registration, next, &format!("Asha {next}"))).await?;
            base::exec(
                reg,
                &t.schema,
                &format!(
                    "UPDATE party_addresses SET line1 = '5 Fort Street', city = 'Mumbai', \
                            postal_code = '400001', row_version = row_version + 1 \
                     WHERE party_id = '{buyer}'; \
                     UPDATE units_of_measure SET gst_uqc = 'NOS', row_version = row_version + 1 \
                     WHERE uom_code = 'EA'; \
                     UPDATE catalog_items SET hsn_sac = '8471', row_version = row_version + 1 \
                     WHERE catalog_item_id = '{good}'"
                ),
            )
            .await;
            let mut rows = vec![(true, 1, first)];
            rows.extend(more);
            let lines = rows
                .iter()
                .map(|(is_good, quantity, price)| {
                    let mut line = base::tline(Some(if *is_good { good } else { service }), None);
                    line.quantity = format!("{quantity}.00000000");
                    line.unit_price = format!("{}.{:04}0000", price / 10_000, price % 10_000);
                    line.uom_code = is_good.then(|| "EA".to_string());
                    line
                })
                .collect();
            let (invoice, version) =
                base::draft(reg, t, base::tdraft(t, DocumentKind::Invoice, buyer, lines)).await;
            base::issue(reg, t, invoice, version, None).await;
            let before = (
                einvoice_of(reg, t, invoice).await,
                ewaybill_of(reg, t, invoice).await,
            );
            let payload = before.0["payload"]
                .as_str()
                .ok_or_else(|| format!("no e-invoice: {}", before.0))?;
            if before.1["payload"].as_str().is_none() {
                return Err(format!("no e-way bill: {}", before.1));
            }
            let gross: Decimal = base::header_journal(reg, t, invoice, "gross_total")
                .await
                .parse()
                .map_err(|_| "gross")?;
            let total = format!("\"TotInvVal\":{:.2}}}", export::round2(gross));
            if !payload.starts_with("[{") {
                return Err("the file is not a list".to_string());
            }
            if !payload.contains(&total) {
                return Err(format!("{total} is not in {payload}"));
            }

            base::exec(
                reg,
                &t.schema,
                &format!(
                    "UPDATE parties SET display_name = display_name || '.', \
                            row_version = row_version + 1 WHERE party_id = '{buyer}'; \
                     UPDATE party_addresses SET line1 = 'Moved', postal_code = '400099', \
                            row_version = row_version + 1 WHERE party_id = '{buyer}'; \
                     UPDATE units_of_measure SET gst_uqc = 'BOX', row_version = row_version + 1 \
                     WHERE uom_code = 'EA'; \
                     UPDATE catalog_items SET hsn_sac = '8517', label = label || '.', \
                            row_version = row_version + 1 WHERE catalog_item_id = '{good}'"
                ),
            )
            .await;
            let after = (
                einvoice_of(reg, t, invoice).await,
                ewaybill_of(reg, t, invoice).await,
            );
            if after != before {
                return Err(format!(
                    "an edit changed the export: {before:?} to {after:?}"
                ));
            }
            Ok(())
        },
    );
}

/// Requirements 12.3 and 13.2 on real documents: a document that lacks
/// something says what in words and gives no file, a draft, a voided document
/// and a services-only e-way bill are refused, and exporting writes nothing.
pub async fn exports_say_what_is_missing(reg: &DbRegistry, t: &Tenant) {
    base::activate_canonical_lane(reg, t).await;
    enable_determining_india(reg, t).await;
    let c = base::cast(reg, t).await;
    let (invoice, version) = base::draft(
        reg,
        t,
        base::tdraft(
            t,
            DocumentKind::Invoice,
            c.same_state,
            vec![base::tline(Some(c.service_18), None)],
        ),
    )
    .await;
    let codes = |out: &Json| -> Vec<String> {
        out["issues"]
            .as_array()
            .expect("issues")
            .iter()
            .map(|i| i["code"].as_str().expect("code").to_string())
            .collect()
    };
    assert_eq!(codes(&einvoice_of(reg, t, invoice).await), ["not_issued"]);
    base::issue(reg, t, invoice, version, None).await;
    // No seller details were saved and the customer has no address.
    let out = einvoice_of(reg, t, invoice).await;
    assert!(out["payload"].is_null());
    let missing = codes(&out);
    assert!(missing.contains(&"seller_details".to_string()), "{out}");
    assert!(missing.contains(&"buyer_details".to_string()), "{out}");
    assert!(!missing.contains(&"buyer_gstin".to_string()), "{out}");
    let bill = ewaybill_of(reg, t, invoice).await;
    assert!(bill["payload"].is_null());
    assert_eq!(bill["refused"][0]["issues"][0]["code"], "no_goods");
    assert!(bill["consignments"][0]["below_threshold"].is_null());
    // Cancelled, it says so and nothing else, and has no file of either kind.
    base::void(reg, t, invoice).await;
    let cancelled = einvoice_of(reg, t, invoice).await;
    assert_eq!(codes(&cancelled), ["cancelled"]);
    assert!(cancelled["payload"].is_null() && cancelled.get("digest").is_none());
    let bill = ewaybill_of(reg, t, invoice).await;
    assert!(bill["payload"].is_null());
    assert_eq!(bill["refused"][0]["issues"][0]["code"], "cancelled");
}

/// A document whose e-invoice was exported and that is then voided has no file
/// any more, alone or in a batch with one that still stands.
pub async fn a_cancelled_document_is_not_exported(reg: &DbRegistry, t: &Tenant) {
    base::activate_canonical_lane(reg, t).await;
    let registration = enable_determining_india(reg, t).await;
    save_seller(reg, t, seller(&registration, 0, "Asha Traders"))
        .await
        .expect("details");
    let buyer = base::make_party(
        reg,
        t,
        "Mumbai Traders",
        Some("REGISTERED"),
        Some(base::HOME_GSTIN),
        &[("BILLING", "IN", "Maharashtra")],
    )
    .await;
    base::exec(
        reg,
        &t.schema,
        &format!(
            "UPDATE party_addresses SET city = 'Mumbai', postal_code = '400001', \
                    row_version = row_version + 1 WHERE party_id = '{buyer}'"
        ),
    )
    .await;
    let mut issued = Vec::new();
    for _ in 0..2 {
        let line = base::tline(Some(t.item_a), None);
        let (id, version) = base::draft(
            reg,
            t,
            base::tdraft(t, DocumentKind::Invoice, buyer, vec![line]),
        )
        .await;
        base::issue(reg, t, id, version, None).await;
        assert!(einvoice_of(reg, t, id).await["payload"].is_string());
        issued.push(id);
    }
    base::void(reg, t, issued[0]).await;
    let (_conn, tx) = begin(reg, t).await;
    let batch = export::load::einvoice_batch(&tx, &t.ctx.entity_id(), &issued)
        .await
        .expect("batch");
    tx.rollback().await.ok();
    assert!(batch["documents"][0]["payload"].is_null());
    assert_eq!(batch["documents"][0]["issues"][0]["code"], "cancelled");
    assert!(batch["documents"][1]["payload"].is_string());
    // The one that stands is alone in the file.
    assert_eq!(batch["payload"], batch["documents"][1]["payload"]);
}

// ---------------------------------------------------------------------------
// What a model may propose (slices 3 and 9)
// ---------------------------------------------------------------------------

fn act_binding(profile_id: &'static str) -> reach::ReachBinding {
    reach::ReachBinding {
        profile_id,
        mode: core_lib::copilot::conversations::types::RunMode::Act,
    }
}

/// The policy sets Property 6 runs under, and whether each refuses a
/// classification: both shipped presets, one that allows everything, one that
/// allows exactly this command, one that denies everything and one that denies
/// exactly this command.
fn policy_sets() -> Vec<(NewPolicySet, bool)> {
    let set = |default_effect, effect: Option<PolicyEffect>| NewPolicySet {
        name: "default".into(),
        description: None,
        default_effect,
        rules: effect
            .map(|effect| NewPolicyRule {
                rule_key: "classify".into(),
                name: "Item codes".into(),
                ordinal: 1,
                effect,
                condition: json!([
                    {"op": "command_in", "values": ["commercial.catalog.classify"]},
                    {"op": "fact_eq", "path": "item_known", "value": true}
                ]),
                approval_spec: None,
            })
            .into_iter()
            .collect(),
        activate: true,
    };
    vec![
        (presets::review_everything(), false),
        (
            presets::routine_on_its_own("1000", "INR").expect("preset"),
            false,
        ),
        (set(PolicyEffect::Allow, None), false),
        (
            set(PolicyEffect::RequireApproval, Some(PolicyEffect::Allow)),
            false,
        ),
        (set(PolicyEffect::Deny, None), true),
        (set(PolicyEffect::Allow, Some(PolicyEffect::Deny)), true),
    ]
}

/// Property 6: AI classification never runs on its own. Under any policy set, a
/// proposal changes no item by itself: it is held for a person, or refused with
/// no approval when the policy denies it. Only a person's approval runs it, once,
/// and the history then says a model proposed it and names that person, the
/// approval and the policy decision. A direct caller cannot state a model's
/// confidence.
/// Validates: Requirements 3.3, 3.4, 14.3.
pub async fn p6_ai_classification_never_runs_on_its_own(reg: &DbRegistry, t: &Tenant) {
    base::activate_canonical_lane(reg, t).await;
    enable_determining_india(reg, t).await;
    let tool = reach::registry::find("items.classify").expect("registered");
    let binding = act_binding("agent.copilot");
    let binding = &binding;
    let item = t.item_b;
    check(
        100,
        (
            0usize..6,
            prop::sample::select(vec!["998311", "998312", "998313", "998314"]),
            0u32..=10_000,
            any::<bool>(),
        ),
        |(set, code, confidence, clicks)| async move {
            let (policy, denies) = policy_sets().swap_remove(set);
            let installed = base::ended(
                workflow::upsert_policy_set(reg, &t.ctx, &key("policy"), policy).await,
                |e| e.reason().to_string(),
            );
            installed?;
            let confidence = Decimal::new(i64::from(confidence), 4)
                .normalize()
                .to_string();
            let args = json!({
                "catalog_item_id": item.to_string(),
                "hsn_sac": code,
                "tax_category": "gst-18",
                "confidence": confidence,
                "rationale": "The item is design work.",
            });
            let codes = format!(
                "SELECT CONCAT(hsn_sac, '|', tax_category, '|', row_version) AS v \
                 FROM catalog_items WHERE catalog_item_id = '{item}'"
            );
            let before = scalar(reg, &t.schema, &codes).await;
            let past = history(reg, t, item).await;
            let unchanged = || async {
                scalar(reg, &t.schema, &codes).await == before
                    && history(reg, t, item).await.len() == past.len()
            };
            let staged = match reach::stage::stage(reg, &t.tctx, binding, tool, &args).await {
                Ok(staged) => staged,
                Err(e) if before.starts_with(&format!("{code}|gst-18|")) => {
                    return match e.to_string().contains("already has") {
                        true => Ok(()),
                        false => Err(format!("refused with {e}")),
                    }
                }
                Err(e) => return Err(format!("not staged: {e}")),
            };
            let shown = staged.readable().to_string();
            if !shown.contains(code) || !shown.contains("design work") {
                return Err(format!("the person is not told what changes: {shown}"));
            }
            let submit = |origin| {
                let staged = &staged;
                async move {
                    act_gate::submit_command(
                        reg,
                        &t.tctx,
                        staged,
                        binding,
                        Some(Uuid::new_v4()),
                        origin,
                    )
                    .await
                    .map_err(|e| e.to_string())
                }
            };
            let alone = submit(act_gate::Origin::Trigger).await?;
            let held = alone.verdict == act_gate::ActVerdict::Held && alone.approval_id.is_some();
            let refused =
                alone.verdict == act_gate::ActVerdict::Denied && alone.approval_id.is_none();
            if (denies && !refused) || (!denies && !held) || !unchanged().await {
                return Err(format!("with nobody asked it ended {alone:?}"));
            }
            if !clicks {
                return Ok(());
            }
            let clicked = submit(act_gate::Origin::Human).await?;
            if denies {
                return match clicked.verdict == act_gate::ActVerdict::Denied && unchanged().await {
                    true => Ok(()),
                    false => Err(format!("a click overrode the policy: {clicked:?}")),
                };
            }
            if clicked.verdict != act_gate::ActVerdict::Committed {
                return Err(format!("the approved proposal ended {clicked:?}"));
            }
            let after = history(reg, t, item).await;
            if after.len() != past.len() + 1 {
                return Err(format!("{} rows after {}", after.len(), past.len()));
            }
            let row = &after[0];
            let want = [
                ("hsn_sac", json!(code)),
                ("origin", json!("MODEL")),
                ("approved_by_kind", json!("USER")),
                ("approved_by_id", json!(t.tctx.user_id)),
                (
                    "approval_id",
                    json!(clicked.approval_id.map(|v| v.to_string())),
                ),
                (
                    "policy_decision_id",
                    json!(clicked.policy_decision_id.map(|v| v.to_string())),
                ),
            ];
            for (name, value) in want {
                if row[name] != value {
                    return Err(format!("{name} is {}, expected {value}", row[name]));
                }
            }
            Ok(())
        },
    );
    let mut direct = classify_spec(item, item_version(reg, t, item).await, "9983", "gst-18");
    direct.confidence = Some("0.9".into());
    assert_eq!(
        classify(reg, t, direct).await,
        Err("model_fields_without_grant".to_string())
    );
}

/// Requirement 8.7: the assistant may name a bill's section and nothing more. A
/// section that is not in force is refused in words, the person reads the name,
/// and the draft holds it with no catch-up.
pub async fn an_assistant_names_a_bills_section(reg: &DbRegistry, t: &Tenant) {
    base::activate_canonical_lane(reg, t).await;
    enable_determining_india(reg, t).await;
    let c = base::cast(reg, t).await;
    let tool = reach::registry::find("ap.draft_bill").expect("registered");
    let binding = act_binding("agent.ap_specialist");
    let args = |section: &str| {
        json!({
            "party_id": c.same_state.to_string(),
            "currency": "INR",
            "withholding_section": section,
            "lines": [{
                "description": "Design work", "quantity": "1", "unit_price": "1000",
                "catalog_item_id": c.service_18.to_string(),
            }],
        })
    };
    let refused = reach::stage::stage(reg, &t.tctx, &binding, tool, &args("S2"))
        .await
        .expect_err("no withholding registration");
    assert!(
        refused.to_string().contains("does not withhold"),
        "{refused}"
    );
    enable_withholding(reg, t).await;
    let refused = reach::stage::stage(reg, &t.tctx, &binding, tool, &args("S9"))
        .await
        .expect_err("no such section");
    assert!(refused.to_string().contains("Section S9"), "{refused}");

    let staged = reach::stage::stage(reg, &t.tctx, &binding, tool, &args("S2"))
        .await
        .expect("staged");
    assert_eq!(staged.facts().extra["withholding_chosen"], json!(true));
    assert!(staged.readable().to_string().contains("Section S2"));
    let out = act_gate::submit_command(
        reg,
        &t.tctx,
        &staged,
        &binding,
        Some(Uuid::new_v4()),
        act_gate::Origin::Human,
    )
    .await
    .expect("submit");
    assert_eq!(out.verdict, act_gate::ActVerdict::Committed, "{out:?}");
    let stored = scalar(
        reg,
        &t.schema,
        "SELECT (detail->'tax'->'withholding')::text AS v FROM commercial_headers_v2 \
         WHERE document_kind = 'BILL' ORDER BY created_at DESC LIMIT 1",
    )
    .await;
    let stored: Json = serde_json::from_str(&stored).expect("stored section");
    assert_eq!(stored["section"], "S2");
    assert_eq!(stored["catch_up_base"], "0.0000");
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
    base::activate_canonical_lane(reg, a).await;
    let a_registration = enable_determining_india(reg, a).await;
    enable_determining_india(reg, b).await;
    save_seller(reg, a, seller(&a_registration, 0, "Tenant A"))
        .await
        .expect("details");
    let c = base::cast(reg, a).await;
    let (a_bill, version) = base::draft(
        reg,
        a,
        base::tdraft(
            a,
            DocumentKind::Bill,
            c.same_state,
            vec![base::tline(Some(c.service_18), None)],
        ),
    )
    .await;
    base::issue(reg, a, a_bill, version, None).await;
    assert!(facts_of(reg, a, a_bill).await.is_some());
    let a_registration = &a_registration;
    let a_party = c.same_state;
    let fingerprint = || async move {
        scalar(
            reg,
            &a.schema,
            "SELECT md5(COALESCE((SELECT string_agg(i::text, '|' ORDER BY i.sku) \
                                  FROM catalog_items i), '') || \
                        COALESCE((SELECT string_agg(c::text, '|' ORDER BY c.classification_id) \
                                  FROM catalog_item_classifications c), '') || \
                        COALESCE((SELECT string_agg(d::text, '|' ORDER BY d.detail_id) \
                                  FROM tax_registration_details d), '') || \
                        COALESCE((SELECT string_agg(s::text, '|' ORDER BY s.event_id) \
                                  FROM tax_registration_schemes s), '') || \
                        COALESCE((SELECT string_agg(f::text, '|' ORDER BY f.header_id) \
                                  FROM commercial_document_gst_facts f), '')) AS v",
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
        // Slices 6 and 7: A's registration, its details, scheme and facts.
        let absent = Err(format!("tax_registration:{a_registration}"));
        let details = save_seller(reg, b, seller(a_registration, 0, "Tenant B")).await;
        let scheme = set_scheme(reg, b, a_registration, None, "2026-07-01").await;
        if details != absent || scheme != absent {
            return Err(format!("tenant B configured A: {details:?} {scheme:?}"));
        }
        // Slice 8: A's parties.
        let party = format!("parties:{a_party}");
        match save_profile(reg, b, a_party, 0, None, None, vec![]).await {
            Err(reason) if reason == party => {}
            other => return Err(format!("tenant B saved a profile for A: {other:?}")),
        }
        // Slices 9 to 13: A's documents are not found by any read or export.
        let (_conn, tx) = begin(reg, b).await;
        let entity = b.ctx.entity_id();
        let foreign = format!("document:{a_bill}");
        let exported = export::load::einvoice(&tx, &entity, &a_bill)
            .await
            .map_err(|e| e.reason().to_string());
        let withheld = doc_withholding::read(&tx, &entity, &a_bill)
            .await
            .map_err(|e| e.reason().to_string())?;
        tx.rollback().await.ok();
        if exported != Err(foreign) || !withheld.is_null() {
            return Err(format!(
                "tenant B read a document of A: {exported:?} {withheld}"
            ));
        }
        if facts_of(reg, b, a_bill).await.is_some() {
            return Err("tenant B read the facts of a document of A".to_string());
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

// ---------------------------------------------------------------------------
// credit on money already paid (spec `expense-credit`)
// ---------------------------------------------------------------------------

/// A bank account over the ledger account `bank`.
async fn bank_account(reg: &DbRegistry, t: &Tenant, bank: Uuid) -> Uuid {
    let id = Uuid::new_v4();
    let (entity, command) = (t.ctx.entity_id(), Uuid::new_v4());
    base::exec(
        reg,
        &t.schema,
        &format!(
            "INSERT INTO bank_accounts (bank_account_id, entity_id, account_key, display_name, \
             currency, external_ref_masked, connector, posting_role, ledger_account_id, status, \
             opened_command_id, opened_by_kind, opened_by_id) \
             VALUES ('{id}','{entity}','{id}','Test bank','INR','xxxx','MANUAL','LEDGER', \
             '{bank}','ACTIVE','{command}','USER','{command}')"
        ),
    )
    .await;
    id
}

/// The accounts and people a paid expense needs.
struct Paid {
    bank_account: Uuid,
    cost: Uuid,
    vendor: Uuid,
    car: Uuid,
    service: Uuid,
}

async fn paid(reg: &DbRegistry, t: &Tenant) -> Paid {
    base::activate_canonical_lane(reg, t).await;
    enable_determining_india(reg, t).await;
    let c = base::cast(reg, t).await;
    let bank = money_accounts(reg, t).await;
    let car = item_spec("CAR", CatalogItemKind::Good, Some("8703"), Some("gst-40"));
    Paid {
        bank_account: bank_account(reg, t, bank).await,
        cost: scalar(
            reg,
            &t.schema,
            "SELECT id::text AS v FROM chart_of_accounts WHERE account_number = '5000'",
        )
        .await
        .parse()
        .expect("cost account"),
        vendor: c.same_state,
        car: id_of(&upsert(reg, t, car).await.expect("car")),
        service: c.service_18,
    }
}

fn code(code: &str) -> PurchaseFacts {
    PurchaseFacts {
        hsn_sac: Some(code.into()),
        ..PurchaseFacts::default()
    }
}

fn stated(outcome: ItcEligibility, reason: &str) -> Option<ItcOverrideSpec> {
    Some(ItcOverrideSpec {
        outcome,
        reason: Some(reason.into()),
    })
}

fn reason_of(e: CommandError) -> String {
    base::ended(Err(e), |e: &CommandError| e.reason().to_string()).expect_err("refused")
}

async fn preview_expense(
    reg: &DbRegistry,
    t: &Tenant,
    vendor: Option<Uuid>,
    amount: Decimal,
    tax_code: Option<&str>,
    purchase: &PurchaseFacts,
) -> Result<Json, String> {
    let (_conn, tx) = begin(reg, t).await;
    let spec = ExpensePreview {
        expense_date: base::date(base::POST_DATE),
        currency: "INR".into(),
        amount,
        vendor_party_id: vendor,
        tax_code: tax_code.map(str::to_string),
        purchase: purchase.clone(),
    };
    quick_entry::preview_expense(&tx, &t.ctx, &spec)
        .await
        .map_err(reason_of)
}

async fn record_expense(
    reg: &DbRegistry,
    t: &Tenant,
    p: &Paid,
    vendor: Option<Uuid>,
    amount: Decimal,
    tax_code: Option<&str>,
    purchase: &PurchaseFacts,
) -> Result<Json, String> {
    let spec = ExpenseSpec {
        book_id: t.book_id,
        bank_account_id: p.bank_account,
        expense_date: base::date(base::POST_DATE),
        currency: "INR".into(),
        amount,
        account_id: p.cost,
        vendor_party_id: vendor,
        tax_code: tax_code.map(str::to_string),
        purchase: purchase.clone(),
        reference: None,
        memo: "Paid by card".into(),
        evidence_id: None,
    };
    base::ended(
        quick_entry::record_expense(reg, &t.ctx, &key("expense"), spec).await,
        |e| e.reason().to_string(),
    )
}

async fn issued_credit(reg: &DbRegistry, t: &Tenant, header: Uuid) -> Json {
    let (_conn, tx) = begin(reg, t).await;
    input_credit::issued(&tx, &t.ctx.entity_id(), &header)
        .await
        .expect("issued credit")
}

/// Property 1 (expense-credit): Preview equals posting. For any amount, tax
/// code, item, code and answer, what the preview says is claimed and what goes to
/// cost is what the issued bill posts and what the read of it says, and what the
/// preview refuses the command refuses for the same reason.
/// Validates: Requirements 3.1, 3.2.
pub async fn expense_credit_p1_preview_equals_posting(reg: &DbRegistry, t: &Tenant) {
    let p = paid(reg, t).await;
    let what = prop_oneof![
        Just("nothing"),
        Just("car"),
        Just("service"),
        Just("8703"),
        Just("998314"),
        Just("9963"),
        Just("12"),
        Just("both"),
    ];
    let answer = prop_oneof![
        3 => Just(None),
        1 => Just(stated(ItcEligibility::Eligible, "Used to teach driving")),
        1 => Just(stated(ItcEligibility::Ineligible, "Bought for staff use")),
        1 => Just(stated(ItcEligibility::Eligible, "because")),
    ];
    let tax = prop::sample::select(vec![None, Some("GST5"), Some("GST18"), Some("GST40")]);
    let p = &p;
    check(
        100,
        (1i64..100_000_000, tax, what, answer, any::<bool>()),
        |(units, tax, what, answer, vendor)| async move {
            let amount = Decimal::new(units, 2);
            let vendor = vendor.then_some(p.vendor);
            let purchase = PurchaseFacts {
                catalog_item_id: match what {
                    "car" | "both" => Some(p.car),
                    "service" => Some(p.service),
                    _ => None,
                },
                hsn_sac: match what {
                    "nothing" | "car" | "service" => None,
                    "both" => Some("8703".into()),
                    code => Some(code.into()),
                },
                itc_override: answer,
            };
            let said = preview_expense(reg, t, vendor, amount, tax, &purchase).await;
            let done = record_expense(reg, t, p, vendor, amount, tax, &purchase).await;
            let (said, done) = match (said, done) {
                (Ok(said), Ok(done)) => (said, done),
                (Err(said), Err(done)) if said == done => return Ok(()),
                (said, done) => return Err(format!("preview {said:?}, command {done:?}")),
            };
            let Some(header) = done["header_id"].as_str() else {
                return match said["makes"] == "JOURNAL" {
                    true => Ok(()),
                    false => Err(format!("a journal was made, not {said}")),
                };
            };
            let header: Uuid = header.parse().map_err(|_| "header id")?;
            let (mut claimed, mut to_cost) = (Decimal::ZERO, Decimal::ZERO);
            for (account, debit, _, _) in posted_tax(reg, t, header).await {
                match account.as_str() {
                    "5000" => to_cost += debit,
                    _ => claimed += debit,
                }
            }
            let money = |v: &Decimal| json!(core_lib::render::format_money(v));
            let read = issued_credit(reg, t, header).await;
            for (from, what) in [(&said, "preview"), (&read, "read")] {
                if from["claimed"] != money(&claimed) || from["to_cost"] != money(&to_cost) {
                    return Err(format!("{what} {from}, posted {claimed} and {to_cost}"));
                }
            }
            if said["why"] != read["lines"][0]["why"]
                || said["input_credit"] != read["lines"][0]["input_credit"]
            {
                return Err(format!("preview {said}, read {read}"));
            }
            Ok(())
        },
    );
}

/// Requirements 1.1 to 1.5, 2.1 and 5.1: the same expense goes to cost while
/// nobody says what it was, and is claimed or blocked once somebody does.
pub async fn an_expense_says_what_was_bought(reg: &DbRegistry, t: &Tenant) {
    let p = paid(reg, t).await;
    let amount = Decimal::from(1180);
    let vendor = Some(p.vendor);
    let mut answered = code("8703");
    answered.itc_override = stated(ItcEligibility::Eligible, "Used to teach driving");
    for (purchase, claimed, why) in [
        (PurchaseFacts::default(), "0.0000", "UNDECIDED"),
        (code("9963"), "0.0000", "UNDECIDED"),
        (code("8703"), "0.0000", "RULE"),
        (code("998314"), "180.0000", "NO_RULE_BLOCKS"),
        (answered, "180.0000", "STATED_BY_PERSON"),
    ] {
        let said = preview_expense(reg, t, vendor, amount, Some("GST18"), &purchase)
            .await
            .expect("preview");
        assert_eq!(said["makes"], "BILL");
        assert_eq!(said["net"], "1000.0000");
        assert_eq!(said["claimed"], claimed, "{said}");
        assert_eq!(said["why"], why, "{said}");
    }

    let done = record_expense(reg, t, &p, vendor, amount, Some("GST18"), &code("998314"))
        .await
        .expect("expense");
    let bill: Uuid = done["header_id"].as_str().expect("bill").parse().unwrap();
    let codes = |header: Uuid| {
        format!(
            "SELECT DISTINCT hsn_sac AS v FROM commercial_line_taxes WHERE header_id = '{header}'"
        )
    };
    assert_eq!(scalar(reg, &t.schema, &codes(bill)).await, "998314");
    let read = issued_credit(reg, t, bill).await;
    assert_eq!(read["claimed"], "180.0000");
    assert_eq!(read["to_cost"], "0.0000");
    assert_eq!(read["lines"][0]["hsn_sac"], "998314");

    let refused = |vendor, tax, purchase: PurchaseFacts| {
        let p = &p;
        async move {
            record_expense(reg, t, p, vendor, amount, tax, &purchase)
                .await
                .expect_err("refused")
        }
    };
    assert_eq!(
        refused(None, None, code("998314")).await,
        "purchase_facts_need_a_bill"
    );
    let answer_only = PurchaseFacts {
        itc_override: stated(ItcEligibility::Eligible, "Used to teach driving"),
        ..PurchaseFacts::default()
    };
    assert_eq!(
        refused(vendor, None, answer_only).await,
        "itc_override_needs_a_tax_code"
    );
    let stranger = PurchaseFacts {
        catalog_item_id: Some(Uuid::new_v4()),
        ..PurchaseFacts::default()
    };
    assert_eq!(
        refused(vendor, Some("GST18"), stranger).await,
        "item_not_active"
    );

    // Someone who is not a vendor is refused before anything is saved, alike.
    base::exec(
        reg,
        &t.schema,
        &format!(
            "UPDATE party_roles SET closed_at = NOW() \
              WHERE party_id = '{}' AND role = 'VENDOR'",
            p.vendor
        ),
    )
    .await;
    let nothing = PurchaseFacts::default();
    let said = preview_expense(reg, t, vendor, amount, Some("GST18"), &nothing).await;
    let done = refused(vendor, Some("GST18"), nothing).await;
    assert!(done.contains("party_role_required:VENDOR"), "{done}");
    assert_eq!(said, Err(done));
}

/// Requirements 2.1 and 3.1 for a bank line: previewed, filed with a code, and
/// not filed again as something else.
pub async fn a_bank_line_says_what_was_bought(reg: &DbRegistry, t: &Tenant) {
    let p = paid(reg, t).await;
    let (line, import, row) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let (entity, bank, who) = (t.ctx.entity_id(), p.bank_account, Uuid::new_v4());
    base::exec(
        reg,
        &t.schema,
        &format!(
            "INSERT INTO bank_imports (import_id, entity_id, bank_account_id, source_kind, \
             source_name, source_sha256, content, content_bytes, parser_name, parser_version, \
             mapping, status, staged_command_id, staged_by_kind, staged_by_id, committed_at) \
             VALUES ('{import}','{entity}','{bank}','CSV','seed','{0:064x}','\\x00',1,'csv',1, \
             '{{}}','COMMITTED','{who}','USER','{who}',NOW()); \
             INSERT INTO bank_import_rows (staged_row_id, import_id, entity_id, \
             bank_account_id, row_index, source_row_key, raw, status) \
             VALUES ('{row}','{import}','{entity}','{bank}',1,'{0:064x}','{{}}','COMMITTED'); \
             INSERT INTO bank_statement_lines (bank_line_id, import_id, staged_row_id, \
             entity_id, bank_account_id, source_row_key, line_fingerprint, booking_date, \
             amount, currency, direction, description, raw, commit_command_id) \
             VALUES ('{line}','{import}','{row}','{entity}','{bank}','{0:064x}','{0:064x}', \
             '{1}',1180,'INR','DEBIT','Consulting','{{}}','{who}')",
            line.as_u128(),
            base::POST_DATE
        ),
    )
    .await;
    let (_conn, tx) = begin(reg, t).await;
    let spec = LinePreview {
        bank_line_id: line,
        party_id: Some(p.vendor),
        tax_code: Some("GST18".into()),
        purchase: code("998314"),
        accounting_date: None,
    };
    let said = quick_entry::preview_line(&tx, &t.ctx, &spec)
        .await
        .expect("preview");
    drop(tx);
    assert_eq!(said["claimed"], "180.0000", "{said}");
    assert_eq!(said["accounting_date"], base::POST_DATE);

    let file = |purchase: PurchaseFacts| {
        let spec = CategorizeSpec {
            bank_line_id: line,
            book_id: t.book_id,
            account_id: Some(p.cost),
            party_id: Some(p.vendor),
            tax_code: Some("GST18".into()),
            purchase,
            memo: "Consulting".into(),
            accounting_date: None,
            match_journal_id: None,
            confirm_separate_entry: false,
            payment_run_line_id: None,
        };
        async move {
            base::ended(
                quick_entry::categorize_line(reg, &t.ctx, &key("line"), spec).await,
                |e| e.reason().to_string(),
            )
        }
    };
    let done = file(code("998314")).await.expect("filed");
    assert_eq!(done["hsn_sac"], "998314");
    let bill: Uuid = done["header_id"].as_str().expect("bill").parse().unwrap();
    assert_eq!(issued_credit(reg, t, bill).await["claimed"], "180.0000");
    let again = file(code("998314")).await.expect("the same again");
    assert_eq!(again["deduplicated"], true);
    assert_eq!(
        file(PurchaseFacts::default()).await,
        Err("line_already_categorised_differently".to_string())
    );
}

/// Requirement 5.2: the preview of a vendor advance is what recording it
/// withholds.
pub async fn a_vendor_advance_previews_what_it_withholds(reg: &DbRegistry, t: &Tenant) {
    base::activate_canonical_lane(reg, t).await;
    enable_determining_india(reg, t).await;
    enable_withholding(reg, t).await;
    let bank = money_accounts(reg, t).await;
    let party = base::cast(reg, t).await.same_state;
    let entity = t.ctx.entity_id();
    let date = base::date(base::POST_DATE);
    let preview = |section: &'static str, cash: Decimal| async move {
        let (_conn, tx) = begin(reg, t).await;
        core_lib::finance::settlements::withholding::preview_advance(
            &tx, &entity, &party, section, "INR", &date, cash,
        )
        .await
        .map_err(|e| e.reason().to_string())
    };
    let cash = Decimal::from(900);
    let said = preview("S2", cash).await.expect("preview");
    let done = advance(reg, t, party, bank, cash, "S2")
        .await
        .expect("advance");
    assert_eq!(said["amount"], done["withholding"]["amount"]);
    assert_eq!(said["rate"], done["withholding"]["rate"]);
    assert_eq!(said["advance"], done["withholding"]["base"]);
    let section = preview("C1", cash).await.expect_err("not in force");
    assert_eq!(
        Err(section),
        advance(reg, t, party, bank, cash, "C1").await.map(|_| ())
    );
}

// ---------------------------------------------------------------------------
// Expense claims
// ---------------------------------------------------------------------------

/// One claim line paid by the employee, tax included.
fn claimed(amount: Decimal, tax_code: Option<&str>, purchase: &PurchaseFacts) -> ClaimLineSpec {
    ClaimLineSpec {
        description: "Taxi and lunch".into(),
        expense_date: base::date(base::POST_DATE),
        category: "TRAVEL".into(),
        paid_by: PaidBy::Personal,
        amount: Some(core_lib::render::format_money(&amount)),
        quantity: None,
        rate_kind: None,
        account_id: None,
        tax_code: tax_code.map(str::to_string),
        purchase: purchase.clone(),
    }
}

/// Make the tenant's party an employee who can be reimbursed.
async fn employ(reg: &DbRegistry, t: &Tenant) {
    base::exec(
        reg,
        &t.schema,
        &format!(
            "INSERT INTO party_roles (party_role_id, entity_id, party_id, role, opened_command_id) \
             VALUES ('{}', '{}', '{}', 'PAYEE', '{}')",
            Uuid::new_v4(),
            t.ctx.entity_id(),
            t.party_id,
            Uuid::new_v4()
        ),
    )
    .await;
}

async fn preview_claim(
    reg: &DbRegistry,
    t: &Tenant,
    amount: Decimal,
    tax_code: Option<&str>,
    purchase: &PurchaseFacts,
) -> Result<Json, String> {
    let (_conn, tx) = begin(reg, t).await;
    let spec = LinePreviewSpec {
        party_id: t.party_id,
        report_date: base::date(base::POST_DATE),
        currency: "INR".into(),
        amount,
        tax_code: tax_code.map(str::to_string),
        purchase: purchase.clone(),
    };
    expenses::preview_claim_line(&tx, &t.ctx, &spec)
        .await
        .map_err(|e| e.reason().to_string())
}

async fn register_claim(
    reg: &DbRegistry,
    t: &Tenant,
    lines: Vec<ClaimLineSpec>,
) -> Result<Uuid, String> {
    let spec = RegisterClaim {
        employee_party_id: t.party_id,
        book_id: t.book_id,
        claim_reference: key("CLAIM"),
        report_date: base::date(base::POST_DATE),
        currency: "INR".into(),
        card_party_id: None,
        beneficiary_id: None,
        received_channel: "API".into(),
        memo: None,
        lines,
        receipts: vec![],
    };
    let done = base::ended(
        expenses::register_claim(reg, &t.ctx, &key("claim"), spec).await,
        |e| e.reason().to_string(),
    )?;
    Ok(id_of_text(&done["claim"]["claim_id"]))
}

fn id_of_text(v: &Json) -> Uuid {
    v.as_str().expect("an id").parse().expect("uuid")
}

/// Submit, approve and post a claim, and return the employee's bill.
async fn post_claim(reg: &DbRegistry, t: &Tenant, claim_id: Uuid) -> Result<Uuid, String> {
    let why = |e: &core_lib::finance::expenses::ExpenseError| e.reason().to_string();
    let on = base::date(base::POST_DATE);
    let submit = SubmitClaim {
        claim_id,
        policy_set_name: core_lib::finance::workflow::policy::DEFAULT_SET_NAME.into(),
        accounting_date: on,
    };
    let done = expenses::submit_claim(reg, &t.ctx, &key("submit"), submit).await;
    let done = base::ended(done, why)?;
    let header = id_of_text(&done["claim"]["employee_header_id"]);
    let approve = DecideClaim {
        claim_id,
        decision: "APPROVE".into(),
        reason: None,
    };
    let done = expenses::decide_claim(reg, &t.ctx, &key("approve"), approve).await;
    base::ended(done, why)?;
    let post = PostClaim {
        claim_id,
        book_id: t.book_id,
        accounting_date: on,
        expected_version: base::header_version(reg, t, header).await,
    };
    let done = expenses::post_claim(reg, &t.ctx, &key("post"), post).await;
    base::ended(done, why)?;
    Ok(header)
}

/// Property 3 (expense-credit): a claim's line is a bill's line. For any amount,
/// tax code, item, code and answer, what the preview says is claimed and goes to
/// cost is what the claim's bill posts and what the read of it says; the bill
/// owes exactly what was claimed; and what the preview refuses, registering or
/// submitting the claim refuses for the same reason.
/// Validates: Requirements 6.1 to 6.4.
pub async fn expense_credit_p3_a_claims_line_is_a_bills_line(reg: &DbRegistry, t: &Tenant) {
    let p = paid(reg, t).await;
    employ(reg, t).await;
    let what = prop::sample::select(vec!["nothing", "car", "service", "8703", "998314", "9963"]);
    let answer = prop_oneof![
        3 => Just(None),
        1 => Just(stated(ItcEligibility::Eligible, "Used to teach driving")),
        1 => Just(stated(ItcEligibility::Ineligible, "Bought for staff use")),
        1 => Just(stated(ItcEligibility::Eligible, "because")),
    ];
    let tax = prop::sample::select(vec![None, Some("GST5"), Some("GST18"), Some("GST40")]);
    let p = &p;
    check(
        100,
        (1i64..100_000_000, tax, what, answer),
        |(units, tax, what, answer)| async move {
            let amount = Decimal::new(units, 2);
            let purchase = PurchaseFacts {
                catalog_item_id: match what {
                    "car" => Some(p.car),
                    "service" => Some(p.service),
                    _ => None,
                },
                hsn_sac: match what {
                    "nothing" | "car" | "service" => None,
                    code => Some(code.into()),
                },
                itc_override: answer,
            };
            let said = preview_claim(reg, t, amount, tax, &purchase).await;
            let made = match register_claim(reg, t, vec![claimed(amount, tax, &purchase)]).await {
                Ok(claim) => post_claim(reg, t, claim).await,
                Err(refused) => Err(refused),
            };
            let (said, header) = match (said, made) {
                (Ok(said), Ok(header)) => (said, header),
                (Err(said), Err(made)) if said == made => return Ok(()),
                (said, made) => return Err(format!("preview {said:?}, claim {made:?}")),
            };
            let (mut credit, mut to_cost) = (Decimal::ZERO, Decimal::ZERO);
            for (account, debit, _, _) in posted_tax(reg, t, header).await {
                match account.as_str() {
                    "5000" => to_cost += debit,
                    _ => credit += debit,
                }
            }
            let money = |v: &Decimal| json!(core_lib::render::format_money(v));
            let read = issued_credit(reg, t, header).await;
            for (from, what) in [(&said, "preview"), (&read, "read")] {
                if from["claimed"] != money(&credit) || from["to_cost"] != money(&to_cost) {
                    return Err(format!("{what} {from}, posted {credit} and {to_cost}"));
                }
            }
            if said["why"] != read["lines"][0]["why"] {
                return Err(format!("preview {said}, read {read}"));
            }
            let owed = format!(
                "SELECT original_amount::text AS v FROM ap_open_items \
                 WHERE origin_header_id = '{header}'"
            );
            let owed: Decimal = scalar(reg, &t.schema, &owed).await.parse().expect("owed");
            match owed == amount {
                true => Ok(()),
                false => Err(format!("claimed {amount} and owed {owed}")),
            }
        },
    );
}

/// Requirements 6.1 to 6.3 on one claim of several lines: each line's tax is
/// claimed or sent to cost on its own, a code is kept on the bill, and an answer
/// is refused from anyone but a person.
pub async fn a_claim_line_says_what_was_bought(reg: &DbRegistry, t: &Tenant) {
    paid(reg, t).await;
    employ(reg, t).await;
    let amount = Decimal::from(1180);
    let mut answered = code("8703");
    answered.itc_override = stated(ItcEligibility::Eligible, "Used to teach driving");
    let bought = [
        (PurchaseFacts::default(), "UNDECIDED"),
        (code("8703"), "RULE"),
        (code("998314"), "NO_RULE_BLOCKS"),
        (answered, "STATED_BY_PERSON"),
    ];
    let lines = bought
        .iter()
        .map(|(purchase, _)| claimed(amount, Some("GST18"), purchase))
        .collect();
    let claim = register_claim(reg, t, lines).await.expect("registered");
    let bill = post_claim(reg, t, claim).await.expect("posted");
    let read = issued_credit(reg, t, bill).await;
    assert_eq!(
        (&read["claimed"], &read["to_cost"]),
        (&json!("360.0000"), &json!("360.0000"))
    );
    for (i, (purchase, why)) in bought.iter().enumerate() {
        let line = &read["lines"][i];
        assert_eq!(
            (&line["why"], &line["net"]),
            (&json!(why), &json!("1000.0000"))
        );
        assert_eq!(line["hsn_sac"], json!(purchase.hsn_sac));
    }
    for (purchase, tax, reason) in [
        (code("87"), Some("GST18"), "invalid_hsn_sac:1"),
        (
            PurchaseFacts {
                catalog_item_id: Some(Uuid::new_v4()),
                ..PurchaseFacts::default()
            },
            Some("GST18"),
            "item_not_active:1",
        ),
        (
            PurchaseFacts {
                itc_override: stated(ItcEligibility::Eligible, "Used to teach driving"),
                ..PurchaseFacts::default()
            },
            None,
            "itc_override_needs_a_tax_code:1",
        ),
    ] {
        let refused = register_claim(reg, t, vec![claimed(amount, tax, &purchase)]).await;
        assert_eq!(refused, Err(reason.to_string()));
    }
}

// ---------------------------------------------------------------------------
// What a customer is shown
// ---------------------------------------------------------------------------

/// A TAN names a deductor, never a seller. With only a withholding
/// registration an invoice and a statement show no tax number and say it is
/// missing; with a GST registration enabled after it, they show the GSTIN. An
/// invoice that froze another number beside its tax is shown with its own.
pub async fn a_tan_is_never_printed(reg: &DbRegistry, t: &Tenant) {
    use core_lib::finance::documents_out::load;
    enable_withholding(reg, t).await;
    let june = ("2026-06-01", "2026-06-30");
    let sell = || async move {
        let line = base::tline(None, None);
        let spec = base::tdraft(t, DocumentKind::Invoice, t.party_id, vec![line]);
        let (header, version) = base::draft(reg, t, spec).await;
        base::issue(reg, t, header, version, None).await;
        header
    };
    let frozen = |header: Uuid| async move {
        let facts = scalar(
            reg,
            &t.schema,
            &format!(
                "SELECT facts::text AS v FROM commercial_document_presentation \
                 WHERE header_id = '{header}'"
            ),
        )
        .await;
        serde_json::from_str::<Json>(&facts).expect("facts")
    };
    let first = frozen(sell().await).await;
    assert_eq!(first["seller"]["tax_id"], Json::Null);
    let missing = first["missing"].as_array().expect("missing");
    assert!(missing.contains(&json!("seller_tax_id")), "{first}");
    let shown = base::statement_tax_id(reg, t, t.party_id, june).await;
    assert_eq!(shown, (None, None));

    enable_determining_india(reg, t).await;
    let c = base::cast(reg, t).await;
    let line = base::tline(Some(c.service_18), None);
    let spec = base::tdraft(t, DocumentKind::Invoice, c.same_state, vec![line]);
    let (header, version) = base::draft(reg, t, spec).await;
    base::issue(reg, t, header, version, None).await;
    let taxed = frozen(header).await;
    assert_eq!(taxed["seller"]["tax_id"], base::HOME_GSTIN);
    let gstin = (Some("GSTIN".into()), Some(base::HOME_GSTIN.to_string()));
    let shown = base::statement_tax_id(reg, t, c.same_state, june).await;
    assert_eq!(shown, gstin);

    // As an earlier version froze it.
    base::exec(
        reg,
        &t.schema,
        &format!(
            "ALTER TABLE commercial_document_presentation DISABLE TRIGGER USER; \
             UPDATE commercial_document_presentation \
             SET facts = jsonb_set(facts, '{{seller,tax_id}}', '\"MUMA12345B\"') \
             WHERE header_id = '{header}'; \
             ALTER TABLE commercial_document_presentation ENABLE TRIGGER USER"
        ),
    )
    .await;
    let (_conn, tx) = begin(reg, t).await;
    let view = load::document(&tx, &t.ctx.entity_id(), &header)
        .await
        .expect("the document");
    tx.rollback().await.ok();
    assert_eq!((view.seller.tax_id_label, view.seller.tax_id), gstin);
}
