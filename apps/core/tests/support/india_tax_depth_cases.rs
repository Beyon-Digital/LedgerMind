//! Shared database cases for India tax depth (roadmap Phase 5d,
//! `.kiro/specs/india-tax-depth/`). Used by `tests/india_tax_depth_db.rs`
//! (any reachable Postgres) and by the container suite
//! (`tests-container/tests/india_tax_depth.rs`), so one body of assertions runs
//! against both. Every case takes a registry and a tenant whose schema already
//! holds the whole tenant template. The plumbing (tenants, drafts, issues, the
//! journal readers) is the Phase 5c suite's own.

use core_lib::db::DbRegistry;
use core_lib::finance::commands::uow::Execution;
use core_lib::finance::commercial::master_data::{
    self as md, classification, CatalogClassifySpec, CatalogItemKind, CatalogItemSpec,
    MasterDataError,
};
use proptest::prelude::*;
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
