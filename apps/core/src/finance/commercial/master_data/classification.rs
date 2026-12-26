//! How a catalog item got its HSN/SAC code and tax category
//! (`india-tax-depth` requirements 2.4 to 2.8).
//!
//! Two commands write the codes: `commercial.catalog.upsert`, with the rest of
//! the item, and `commercial.catalog.classify`, which sets only the codes. Both
//! call [`record`] in their own transaction, so the item always carries the
//! latest history row's new values and every change says who made it.
//!
//! Whether a model proposed a change is never something the payload says. It is
//! read from the act grant the command runs under ([`uow::current_grant`]), and
//! the approver and the policy decision from the approval itself.

use std::collections::BTreeSet;
use std::str::FromStr;

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::catalog;
use super::digest;
use super::error::MasterDataError;
use super::rowutil;
use super::types::{CatalogClassifySpec, CatalogItem, CatalogItemKind};
use crate::finance::commands::uow::{self, Invocation};
use crate::tax::hsn;
use crate::tax::registrations::{RegistrationSelector, Resolver};

/// The longest rationale kept with a model's proposal.
pub const RATIONALE_MAX_CHARS: usize = 500;
/// The most fractional digits a confidence may have.
const CONFIDENCE_SCALE: u32 = 4;

/// The two codes of an item. An absent value is not set.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Codes {
    pub hsn_sac: Option<String>,
    pub tax_category: Option<String>,
}

fn stated(value: &str) -> Option<String> {
    (!value.is_empty()).then(|| value.to_string())
}

impl Codes {
    pub fn of(item: &CatalogItem) -> Self {
        Codes {
            hsn_sac: item.hsn_sac.clone(),
            tax_category: item.tax_category.clone(),
        }
    }

    /// The codes after an upsert: an absent value keeps the stored one, an
    /// empty one clears it.
    pub fn patched(&self, hsn_sac: Option<&str>, tax_category: Option<&str>) -> Self {
        Codes {
            hsn_sac: hsn_sac.map_or_else(|| self.hsn_sac.clone(), stated),
            tax_category: tax_category.map_or_else(|| self.tax_category.clone(), stated),
        }
    }

    /// Whether an item of `kind` may carry this HSN/SAC code (requirement
    /// 2.2). No code is always allowed.
    pub fn check_code(&self, kind: CatalogItemKind) -> Result<(), MasterDataError> {
        match &self.hsn_sac {
            Some(code) => hsn::validate_code(kind, code).map_err(MasterDataError::forbidden),
            None => Ok(()),
        }
    }
}

/// Which command wrote a change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Writer {
    Upsert,
    Classify,
}

impl Writer {
    pub fn as_str(&self) -> &'static str {
        match self {
            Writer::Upsert => "UPSERT",
            Writer::Classify => "CLASSIFY",
        }
    }
}

/// One change of an item's codes.
pub struct Change<'a> {
    pub catalog_item_id: Uuid,
    pub before: &'a Codes,
    pub after: &'a Codes,
    pub writer: Writer,
    pub confidence: Option<Decimal>,
    pub rationale: Option<String>,
}

/// Who stands behind a change.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Provenance {
    origin: &'static str,
    approved_by_kind: String,
    approved_by_id: String,
    approval_id: Option<Uuid>,
    policy_decision_id: Option<Uuid>,
}

/// Without a grant, the caller is a person acting directly. Under one, a model
/// proposed the write: the approver is whoever decided the approval last, and
/// the policy decision is the one the approval was requested under.
async fn provenance(
    tx: &DatabaseTransaction,
    inv: &Invocation,
) -> Result<Provenance, MasterDataError> {
    let Some(grant) = uow::current_grant() else {
        return Ok(Provenance {
            origin: "PERSON",
            approved_by_kind: inv.context.principal().kind_str().to_string(),
            approved_by_id: inv.context.principal().id().to_string(),
            approval_id: None,
            policy_decision_id: None,
        });
    };
    let row = tx
        .query_one(rowutil::stmt(
            "SELECT s.actor->>'kind' AS actor_kind, s.actor->>'id' AS actor_id, \
                    a.policy_versions->>'policy_decision_id' AS policy_decision_id \
             FROM approvals a \
             JOIN approval_steps s ON s.approval_id = a.approval_id \
             WHERE a.approval_id = $1::uuid AND a.entity_id = $2::uuid \
             ORDER BY s.seq DESC LIMIT 1",
            vec![
                grant.approval_id.to_string().into(),
                inv.context.entity_id().to_string().into(),
            ],
        ))
        .await?
        .ok_or_else(|| MasterDataError::dependency("classification_approval_missing"))?;
    Ok(Provenance {
        origin: "MODEL",
        approved_by_kind: rowutil::req_str(&row, "actor_kind")?,
        approved_by_id: rowutil::req_str(&row, "actor_id")?,
        approval_id: Some(grant.approval_id),
        policy_decision_id: rowutil::opt_uuid(
            rowutil::opt_str(&row, "policy_decision_id")?,
            "policy_decision_id",
        )?,
    })
}

/// Append the history row of a change; nothing is written when neither code
/// changed. The caller holds the item's row lock (or has just inserted it), so
/// the sequence cannot be taken twice.
pub async fn record(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    change: &Change<'_>,
) -> Result<(), MasterDataError> {
    if change.before == change.after {
        return Ok(());
    }
    let item = change.catalog_item_id.to_string();
    let seq = tx
        .query_one(rowutil::stmt(
            "SELECT (COALESCE(MAX(seq), 0) + 1)::text AS seq \
             FROM catalog_item_classifications WHERE catalog_item_id = $1::uuid",
            vec![item.clone().into()],
        ))
        .await?
        .ok_or_else(|| MasterDataError::dependency("classification_seq"))
        .and_then(|row| rowutil::req_i32(&row, "seq"))?;
    let by = provenance(tx, inv).await?;
    tx.execute(rowutil::stmt(
        "INSERT INTO catalog_item_classifications \
         (classification_id, entity_id, catalog_item_id, seq, writer, prev_hsn_sac, \
          prev_tax_category, hsn_sac, tax_category, origin, confidence, rationale, \
          approved_by_kind, approved_by_id, approval_id, policy_decision_id, \
          dictionary_version, command_id) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5, $6, $7, $8, $9, $10, \
                 $11::numeric, $12, $13, $14, $15::uuid, $16::uuid, $17, $18::uuid)",
        vec![
            digest::classification_identity(&change.catalog_item_id, seq)
                .to_string()
                .into(),
            inv.context.entity_id().to_string().into(),
            item.into(),
            seq.into(),
            change.writer.as_str().into(),
            change.before.hsn_sac.clone().into(),
            change.before.tax_category.clone().into(),
            change.after.hsn_sac.clone().into(),
            change.after.tax_category.clone().into(),
            by.origin.into(),
            change.confidence.map(|c| c.to_string()).into(),
            change.rationale.clone().into(),
            by.approved_by_kind.into(),
            by.approved_by_id.into(),
            by.approval_id.map(|v| v.to_string()).into(),
            by.policy_decision_id.map(|v| v.to_string()).into(),
            hsn::dictionary().version.clone().into(),
            inv.command_id.to_string().into(),
        ],
    ))
    .await?;
    Ok(())
}

/// The tax categories the entity's active India registrations can resolve: the
/// ones named by a rule of their pinned pack version (requirement 2.5).
pub async fn resolvable_categories(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
) -> Result<BTreeSet<String>, MasterDataError> {
    let resolver = Resolver::load_tx(tx, Some(entity_id), RegistrationSelector::default())
        .await
        .map_err(|e| MasterDataError::dependency(format!("tax_resolution:{e}")))?;
    let mut categories = BTreeSet::new();
    for registration in resolver.determining() {
        if registration.jurisdiction != "IN" {
            continue;
        }
        let Some(pack) = resolver.descriptor_for(&registration.id) else {
            continue;
        };
        for code in pack.jurisdictions.iter().flat_map(|j| &j.codes) {
            let named = code
                .applies_when
                .as_ref()
                .and_then(|w| w.item_category.as_ref());
            categories.extend(named.into_iter().flatten().cloned());
        }
    }
    Ok(categories)
}

/// A model's confidence: decimal text from 0 to 1 with at most four digits.
pub fn parse_confidence(value: &str) -> Result<Decimal, MasterDataError> {
    Decimal::from_str(value)
        .ok()
        .filter(|c| {
            *c >= Decimal::ZERO && *c <= Decimal::ONE && c.normalize().scale() <= CONFIDENCE_SCALE
        })
        .ok_or_else(|| MasterDataError::forbidden("invalid_confidence"))
}

/// `commercial.catalog.classify`.
pub async fn classify(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    spec: &CatalogClassifySpec,
) -> Result<CatalogItem, MasterDataError> {
    // Only an approved proposal carries a model's confidence and reasons.
    if uow::current_grant().is_none() && (spec.confidence.is_some() || spec.rationale.is_some()) {
        return Err(MasterDataError::forbidden("model_fields_without_grant"));
    }
    let confidence = spec
        .confidence
        .as_deref()
        .map(parse_confidence)
        .transpose()?;
    if spec
        .rationale
        .as_deref()
        .is_some_and(|r| r.chars().count() > RATIONALE_MAX_CHARS)
    {
        return Err(MasterDataError::forbidden("rationale_too_long"));
    }
    let entity_id = inv.context.entity_id();
    let item = catalog::lock_item_by_id(tx, entity_id, spec.catalog_item_id)
        .await?
        .ok_or_else(|| MasterDataError::not_found("catalog_items", spec.catalog_item_id))?;
    if item.row_version != spec.expected_version {
        return Err(MasterDataError::version_conflict(
            "catalog_items",
            spec.catalog_item_id,
        ));
    }
    let before = Codes::of(&item);
    let after = Codes {
        hsn_sac: stated(&spec.hsn_sac),
        tax_category: stated(&spec.tax_category),
    };
    after.check_code(item.item_kind)?;
    if let Some(category) = &after.tax_category {
        if !resolvable_categories(tx, entity_id)
            .await?
            .contains(category)
        {
            return Err(MasterDataError::forbidden("tax_category_not_resolvable"));
        }
    }
    if before == after {
        return Ok(item);
    }
    tx.execute(rowutil::stmt(
        "UPDATE catalog_items SET hsn_sac = $2, tax_category = $3, updated_at = NOW(), \
         row_version = row_version + 1 WHERE catalog_item_id = $1::uuid",
        vec![
            spec.catalog_item_id.to_string().into(),
            after.hsn_sac.clone().into(),
            after.tax_category.clone().into(),
        ],
    ))
    .await?;
    record(
        tx,
        inv,
        &Change {
            catalog_item_id: spec.catalog_item_id,
            before: &before,
            after: &after,
            writer: Writer::Classify,
            confidence,
            rationale: spec.rationale.clone(),
        },
    )
    .await?;
    catalog::get_item_by_id(tx, spec.catalog_item_id)
        .await?
        .ok_or_else(|| MasterDataError::dependency("catalog_item_readback"))
}

fn item_json(item: &CatalogItem, problem: Option<&str>) -> serde_json::Value {
    serde_json::json!({
        "catalog_item_id": item.catalog_item_id.to_string(),
        "sku": item.sku,
        "label": item.label,
        "item_kind": item.item_kind.as_str(),
        "hsn_sac": item.hsn_sac,
        "tax_category": item.tax_category,
        "row_version": item.row_version,
        "problem": problem,
    })
}

/// Active items that still need a code: none stored, or one the dictionary
/// refuses for that kind of item (requirement 2.6). In SKU order, at most
/// `limit`, with whether more remain.
pub async fn unclassified_items(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    limit: usize,
) -> Result<serde_json::Value, MasterDataError> {
    let mut items = Vec::new();
    let mut truncated = false;
    let mut after = String::new();
    // Whether a stored code is valid is the dictionary's answer, so rows are
    // read in pages until enough are found.
    'pages: loop {
        let page = catalog::active_items_after(tx, entity_id, &after).await?;
        let Some(last) = page.last() else { break };
        after = last.sku.clone();
        for item in &page {
            let problem = match item.hsn_sac.as_deref() {
                None => Some("not_classified"),
                Some(code) => hsn::validate_code(item.item_kind, code).err(),
            };
            if problem.is_none() {
                continue;
            }
            if items.len() == limit {
                truncated = true;
                break 'pages;
            }
            items.push(item_json(item, problem));
        }
    }
    Ok(serde_json::json!({
        "items": items,
        "truncated": truncated,
        "dictionary_version": hsn::dictionary().version,
    }))
}

/// The history of one item's codes, newest first.
pub async fn history(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    catalog_item_id: Uuid,
) -> Result<serde_json::Value, MasterDataError> {
    let rows = tx
        .query_all(rowutil::stmt(
            "SELECT classification_id::text AS classification_id, seq::text AS seq, writer, \
                    prev_hsn_sac, prev_tax_category, hsn_sac, tax_category, origin, \
                    confidence::text AS confidence, rationale, approved_by_kind, \
                    approved_by_id, approval_id::text AS approval_id, \
                    policy_decision_id::text AS policy_decision_id, dictionary_version, \
                    created_at \
             FROM catalog_item_classifications \
             WHERE entity_id = $1::uuid AND catalog_item_id = $2::uuid \
             ORDER BY catalog_item_classifications.seq DESC LIMIT 200",
            vec![
                entity_id.to_string().into(),
                catalog_item_id.to_string().into(),
            ],
        ))
        .await?;
    let entries = rows
        .iter()
        .map(|r| {
            let text = |col: &str| rowutil::opt_str(r, col);
            let described = |code: Option<String>| -> Option<String> {
                code.and_then(|c| hsn::dictionary().describe(&c).map(str::to_string))
            };
            Ok(serde_json::json!({
                "classification_id": text("classification_id")?,
                "seq": rowutil::req_i32(r, "seq")?,
                "writer": text("writer")?,
                "prev_hsn_sac": text("prev_hsn_sac")?,
                "prev_tax_category": text("prev_tax_category")?,
                "hsn_sac": text("hsn_sac")?,
                "description": described(text("hsn_sac")?),
                "tax_category": text("tax_category")?,
                "origin": text("origin")?,
                "confidence": text("confidence")?,
                "rationale": text("rationale")?,
                "approved_by_kind": text("approved_by_kind")?,
                "approved_by_id": text("approved_by_id")?,
                "approval_id": text("approval_id")?,
                "policy_decision_id": text("policy_decision_id")?,
                "dictionary_version": text("dictionary_version")?,
                "created_at": rowutil::ts(r, "created_at")
                    .map(crate::render::format_utc_isoformat),
            }))
        })
        .collect::<Result<Vec<_>, MasterDataError>>()?;
    Ok(serde_json::json!({
        "catalog_item_id": catalog_item_id.to_string(),
        "entries": entries,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_patch_keeps_clears_or_sets_each_code() {
        let stored = Codes {
            hsn_sac: Some("8471".into()),
            tax_category: Some("gst-18".into()),
        };
        assert_eq!(stored.patched(None, None), stored);
        assert_eq!(stored.patched(Some(""), Some("")), Codes::default());
        assert_eq!(
            stored.patched(Some("847130"), None),
            Codes {
                hsn_sac: Some("847130".into()),
                tax_category: Some("gst-18".into()),
            }
        );
    }

    #[test]
    fn a_confidence_is_exact_and_between_nought_and_one() {
        for ok in ["0", "1", "0.5", "0.9999", "1.0000"] {
            assert!(parse_confidence(ok).is_ok(), "{ok}");
        }
        for bad in ["-0.1", "1.0001", "0.12345", "high", ""] {
            assert_eq!(
                parse_confidence(bad).map_err(|e| e.reason().to_string()),
                Err("invalid_confidence".to_string()),
                "{bad}"
            );
        }
    }
}
