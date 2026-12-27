//! `items.classify`: a model proposes an item's HSN or SAC code and tax category
//! through `commercial.catalog.classify` (`india-tax-depth` requirement 3). It is
//! `Review::Always`: whatever the policy says, a person reads the old and new
//! codes in words, the tax a sale would carry today, the model's confidence and
//! its reason, and decides. The history then says a model proposed it and who
//! approved it.
//!
//! The item's version is read here, never taken from the model, and is bound to
//! the approval, so an item changed in between makes the proposal stale.

use sea_orm::DatabaseTransaction;
use serde_json::{json, Map, Value};
use uuid::Uuid;

use super::super::tool::{BoxFut, ReachError, ReachTool, Review, Source, ToolFacts, Undo};
use super::common;
use super::everyday::{broken, look, observe_version, unread, Checked};
use super::submissions::{display_str, payload_id};
use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::clock;
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::Execution;
use crate::finance::commercial::master_data::catalog;
use crate::finance::commercial::master_data::classification::{
    resolvable_categories, RATIONALE_MAX_CHARS,
};
use crate::finance::commercial::master_data::service::{self, OP_CATALOG_CLASSIFY};
use crate::finance::commercial::master_data::types::{
    CatalogClassifySpec, CatalogItem, CatalogItemStatus,
};
use crate::finance::copilot::act_gate::ObserveFn;
use crate::finance::copilot::grounding::GroundingError;
use crate::finance::copilot::readable::{undo_sentence, Accounts, Change, ReadableChange, Tax};
use crate::tax::hsn;
use crate::tax::registrations::{resolve_tx, ResolveRequest};
use crate::tax::scheme::scheme_on;

const KEYS: &[&str] = &[
    "catalog_item_id",
    "hsn_sac",
    "tax_category",
    "confidence",
    "rationale",
];
const MAX_CATEGORY: usize = 64;
/// Digits after the point the history keeps of a confidence.
const CONFIDENCE_PLACES: u32 = 4;
const VERSION_SQL: &str = "SELECT row_version::bigint AS v FROM catalog_items \
     WHERE catalog_item_id = $1::uuid FOR UPDATE";
const UNDO: Undo = Undo::Manual(
    "Nothing is posted and documents already issued keep their codes. A person can change the codes back on the item's screen.",
);

pub struct ClassifyItemTool;

pub static ITEMS_CLASSIFY: ClassifyItemTool = ClassifyItemTool;

/// A code with what it stands for, as the dictionary words it.
fn code_words(code: &str) -> String {
    match hsn::dictionary().describe(code) {
        Some(description) => format!("{code} {description}"),
        None => code.to_string(),
    }
}

fn refusal(reason: &str) -> &'static str {
    match reason {
        hsn::SAC_ON_GOODS => "that is a service code and the item is goods",
        hsn::HSN_ON_SERVICE => "that is a goods code and the item is a service",
        _ => "that HSN or SAC code does not exist; search the codes first",
    }
}

impl ReachTool for ClassifyItemTool {
    fn name(&self) -> &'static str {
        "items.classify"
    }
    fn op(&self) -> &'static str {
        OP_CATALOG_CLASSIFY
    }
    fn caps_all(&self) -> &'static [&'static str] {
        &["party:write"]
    }
    fn review(&self) -> Review {
        Review::Always
    }
    fn fact_keys(&self) -> &'static [&'static str] {
        &["classification_confidence", "item_known"]
    }
    fn amount_bearing(&self) -> bool {
        false
    }
    fn undo(&self) -> Undo {
        UNDO
    }
    fn compensator(&self) -> Option<&'static str> {
        None
    }
    fn groups(&self) -> &'static [&'static str] {
        &["items"]
    }
    fn description(&self) -> &'static str {
        "Propose an existing item's HSN or SAC code and GST tax category, with how sure you are and why. A person always decides. Look up the item's id and search the codes first; never invent a code."
    }
    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "catalog_item_id": {"type": "string", "description": "Id of an existing active item."},
                "hsn_sac": {"type": "string", "description": "HSN code for goods or SAC code for a service: 4, 6 or 8 digits."},
                "tax_category": {"type": "string", "maxLength": MAX_CATEGORY, "description": "A tax category of the workspace's GST registration, e.g. gst-18."},
                "confidence": {"type": "string", "description": "How sure you are, a decimal string from 0 to 1, at most 4 places."},
                "rationale": {"type": "string", "maxLength": RATIONALE_MAX_CHARS, "description": "Why this code fits the item, in one or two sentences."}
            },
            "required": KEYS,
            "additionalProperties": false
        })
    }

    fn normalise(&self, raw: &Value) -> Result<Value, ReachError> {
        let invalid = |why: &str| ReachError::Invalid(why.to_string());
        let o = common::object(raw, "the arguments")?;
        common::only_keys(o, KEYS, "the arguments")?;
        let code = common::text(o, "hsn_sac", 8, true)?.unwrap_or_default();
        if !hsn::is_code_shape(&code) {
            return Err(invalid("hsn_sac must be 4, 6 or 8 digits"));
        }
        let category = common::text(o, "tax_category", MAX_CATEGORY, true)?.unwrap_or_default();
        let confidence = common::decimal(
            o,
            "confidence",
            CONFIDENCE_PLACES,
            rust_decimal::Decimal::ZERO,
            false,
            Some(rust_decimal::Decimal::ONE),
        )?
        .ok_or_else(|| invalid("confidence is required"))?;
        let rationale =
            common::text(o, "rationale", RATIONALE_MAX_CHARS, true)?.unwrap_or_default();
        Ok(json!({
            "catalog_item_id": common::uuid(o, "catalog_item_id")?.to_string(),
            "hsn_sac": code,
            "tax_category": category,
            "confidence": confidence.to_string(),
            "rationale": rationale,
        }))
    }

    fn facts<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<ToolFacts, ReachError>> {
        Box::pin(async move {
            let item_id = payload_id(payload, "catalog_item_id")?;
            let text = |key: &str| payload[key].as_str().unwrap_or_default().to_string();
            let (code, category) = (text("hsn_sac"), text("tax_category"));
            let entity = ctx.entity_id();
            let (wanted_code, wanted_category) = (code.clone(), category.clone());
            let (item, tax_today) = look(registry, ctx, move |tx| {
                Box::pin(async move {
                    let item = match read_item(tx, entity, item_id).await? {
                        Ok(item) => item,
                        Err(why) => return Ok(Err(why)),
                    };
                    if let Err(reason) = hsn::validate_code(item.item_kind, &wanted_code) {
                        return Ok(Err(refusal(reason).to_string()));
                    }
                    let known = resolvable_categories(tx, entity).await.map_err(broken)?;
                    if !known.contains(&wanted_category) {
                        return Ok(Err(match known.len() {
                            0 => "the workspace has no active GST registration that decides tax"
                                .to_string(),
                            _ => format!(
                                "that tax category is not one the workspace can use; it is one of {}",
                                known.into_iter().collect::<Vec<_>>().join(", ")
                            ),
                        }));
                    }
                    if item.hsn_sac.as_deref() == Some(wanted_code.as_str())
                        && item.tax_category.as_deref() == Some(wanted_category.as_str())
                    {
                        return Ok(Err("the item already has those codes".to_string()));
                    }
                    let today = clock::today(tx, &entity).await?.to_string();
                    let words = tax_words(tx, entity, &wanted_category, &today).await?;
                    Ok(Ok((item, words)))
                })
            })
            .await?;
            let mut extra = Map::new();
            extra.insert("item_known".into(), json!(true));
            extra.insert(
                "classification_confidence".into(),
                payload["confidence"].clone(),
            );
            let mut display = Map::new();
            display.insert("name".into(), json!(item.label));
            display.insert("sku".into(), json!(item.sku));
            display.insert(
                "code_before".into(),
                json!(item.hsn_sac.as_deref().map(code_words)),
            );
            display.insert("code_after".into(), json!(code_words(&code)));
            display.insert("category_before".into(), json!(item.tax_category));
            display.insert("tax_today".into(), json!(tax_today));
            Ok(ToolFacts {
                extra,
                source: Some(Source {
                    kind: "CATALOG_ITEM".to_string(),
                    id: item_id.to_string(),
                    version: Some(item.row_version),
                }),
                display,
                ..ToolFacts::default()
            })
        })
    }

    fn observe(&self, payload: &Value) -> Option<ObserveFn> {
        let id = payload.get("catalog_item_id")?.as_str()?.to_string();
        Some(observe_version(VERSION_SQL, id))
    }

    fn exec<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        idempotency_key: &'a str,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<Execution, CommandError>> {
        Box::pin(async move {
            let catalog_item_id = payload_id(payload, "catalog_item_id")
                .map_err(|_| CommandError::forbidden("item_payload_invalid"))?;
            let entity = ctx.entity_id();
            let item = look(registry, ctx, move |tx| {
                Box::pin(read_item(tx, entity, catalog_item_id))
            })
            .await
            .map_err(unread)?;
            let text = |key: &str| payload[key].as_str().unwrap_or_default().to_string();
            service::classify_catalog_item(
                registry,
                ctx,
                idempotency_key,
                CatalogClassifySpec {
                    catalog_item_id,
                    expected_version: item.row_version,
                    hsn_sac: text("hsn_sac"),
                    tax_category: text("tax_category"),
                    confidence: Some(text("confidence")),
                    rationale: Some(text("rationale")),
                },
            )
            .await
            .map_err(CommandError::from)
        })
    }

    fn readable(&self, payload: &Value, facts: &ToolFacts) -> ReadableChange {
        let name = display_str(facts, "name").unwrap_or("an item");
        let subject = match display_str(facts, "sku") {
            Some(sku) => format!("{name} ({sku})"),
            None => name.to_string(),
        };
        let code = display_str(facts, "code_after")
            .or_else(|| payload["hsn_sac"].as_str())
            .unwrap_or("a new code");
        let change = |field: &str, before: Option<&str>, after: Option<&str>| Change {
            subject: subject.clone(),
            field: field.to_string(),
            before: before.map(str::to_string),
            after: after.map(str::to_string),
        };
        ReadableChange::new(
            format!("Classify {subject} as {code}"),
            Accounts::None {
                reason: "No ledger entry is written.".to_string(),
            },
            Tax::None {
                reason: "No tax is recorded; later documents use the new category.".to_string(),
            },
            undo_sentence(self.undo()),
        )
        .with_change(change(
            "HSN or SAC code",
            display_str(facts, "code_before"),
            Some(code),
        ))
        .with_change(change(
            "Tax category",
            display_str(facts, "category_before"),
            payload["tax_category"].as_str(),
        ))
        .with_change(change(
            "Tax on a sale today",
            None,
            Some(display_str(facts, "tax_today").unwrap_or("Not known")),
        ))
        .with_change(change(
            "The assistant's confidence, 0 to 1",
            None,
            payload["confidence"].as_str(),
        ))
        .with_model_text(
            "Why the assistant chose it",
            payload["rationale"].as_str().unwrap_or_default(),
        )
    }
}

async fn read_item(
    tx: &DatabaseTransaction,
    entity: Uuid,
    item_id: Uuid,
) -> Result<Checked<CatalogItem>, GroundingError> {
    let item = catalog::get_item_by_id(tx, item_id)
        .await
        .map_err(broken)?
        .filter(|i| i.entity_id == entity);
    Ok(match item {
        None => Err("that item does not exist".to_string()),
        Some(i) if i.status != CatalogItemStatus::Active => {
            Err("that item is not active".to_string())
        }
        Some(i) => Ok(i),
    })
}

/// What a sale of the category to a registered customer would carry today, as
/// the workspace's own registration resolves it.
async fn tax_words(
    tx: &DatabaseTransaction,
    entity: Uuid,
    category: &str,
    today: &str,
) -> Result<String, GroundingError> {
    let rows = resolve_tx(
        tx,
        Some(entity),
        &ResolveRequest {
            registration_id: None,
            jurisdiction: Some("IN".into()),
            counterparty_country: Some("IN".into()),
            counterparty_region: None,
            home_region: None,
            document_date: Some(today.to_string()),
            direction: Some("OUTPUT".into()),
            item_category: Some(category.to_string()),
            party_treatment: Some("registered".into()),
            reverse_charge: Some(false),
            home_scheme: Some("regular".into()),
        },
    )
    .await
    .map_err(broken)?;
    if let Some(row) = rows.first() {
        let scheme = scheme_on(tx, &row.registration_id, today)
            .await
            .map_err(broken)?;
        if scheme.is_composition() {
            return Ok("None is charged: the registration is under the composition scheme".into());
        }
    }
    let mut names: Vec<&str> = Vec::new();
    for row in &rows {
        if !names.contains(&row.code.name.as_str()) {
            names.push(&row.code.name);
        }
    }
    Ok(match names.is_empty() {
        true => "Not decided by the category alone".into(),
        false => names.join("; "),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::finance::copilot::reach::gate::offered_reason;
    use proptest::prelude::*;

    const ID: &str = "6f9619ff-8b86-d011-b42d-00c04fc964ff";

    fn args() -> Value {
        json!({
            "catalog_item_id": ID.to_uppercase(),
            "hsn_sac": " 998314 ",
            "tax_category": "gst-18",
            "confidence": "0.80",
            "rationale": "  The item is software design work.  ",
        })
    }

    #[test]
    fn the_arguments_are_closed_and_canonical() {
        let n = ITEMS_CLASSIFY.normalise(&args()).unwrap();
        assert_eq!(n["catalog_item_id"], ID);
        assert_eq!(n["hsn_sac"], "998314");
        assert_eq!(n["confidence"], "0.8");
        assert_eq!(n["rationale"], "The item is software design work.");
        assert_eq!(ITEMS_CLASSIFY.normalise(&n).unwrap(), n);
        for (key, value) in [
            ("expected_version", json!(3)),
            ("status", json!("ACTIVE")),
            ("confidence", json!(0.8)),
            ("confidence", json!("1.1")),
            ("confidence", json!("-0.1")),
            ("confidence", json!("0.12345")),
            ("hsn_sac", json!("99831")),
            ("hsn_sac", json!("99AB14")),
            ("tax_category", json!("")),
            ("rationale", json!("x".repeat(RATIONALE_MAX_CHARS + 1))),
        ] {
            let mut bad = args();
            bad[key] = value.clone();
            assert!(ITEMS_CLASSIFY.normalise(&bad).is_err(), "{key}: {value}");
        }
        for key in KEYS {
            let mut bad = args();
            bad.as_object_mut().unwrap().remove(*key);
            assert!(ITEMS_CLASSIFY.normalise(&bad).is_err(), "{key} missing");
        }
    }

    #[test]
    fn it_is_offered_and_always_needs_a_person() {
        assert!(offered_reason(ITEMS_CLASSIFY.op()).is_none());
        assert_eq!(ITEMS_CLASSIFY.review(), Review::Always);
        assert!(ITEMS_CLASSIFY
            .observe(&json!({"catalog_item_id": ID}))
            .is_some());
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(200))]

        #[test]
        fn normalising_twice_changes_nothing(
            code in "[0-9]{4}|[0-9]{6}|[0-9]{8}",
            confidence in 0u32..=10_000,
            zeros in 0usize..3,
            rationale in "[a-zA-Z ]{0,60}[a-z]",
        ) {
            let mut raw = args();
            raw["hsn_sac"] = json!(code);
            let mut text = rust_decimal::Decimal::new(i64::from(confidence), 4).to_string();
            text.push_str(&"0".repeat(zeros));
            raw["confidence"] = json!(text);
            raw["rationale"] = json!(rationale);
            let once = ITEMS_CLASSIFY.normalise(&raw).unwrap();
            prop_assert_eq!(&ITEMS_CLASSIFY.normalise(&once).unwrap(), &once);
        }
    }
}
