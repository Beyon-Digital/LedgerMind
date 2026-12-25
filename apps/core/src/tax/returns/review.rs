//! What a person decides about a period (`india-gst-returns` requirement 4.5),
//! saved by `tax.return.review`.
//!
//! A command sends only what changed, because a period can name more documents
//! than one command carries; what is stored is always the whole set, so any
//! revision can be read on its own. A `null` takes a decision back.

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use uuid::Uuid;

use super::books::SupplierRef;
use super::classify::Reported;
use super::values::{Heads, Nature};
use super::{col, filing, lock_entity, registration, require_person, stmt, ReturnForm, TaxPeriod};
use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::digest::{canonical_json, sha256_hex};
use crate::finance::commands::uow::{self, Invocation};
use crate::finance::commands::{CommandError, Execution};
use crate::tax::commands::{envelope, recorded, require_configure};
use crate::tax::gst::{valid_gstin, ItcConditions};
use crate::tax::profile::types::invalid;

/// More than any credit ledger holds, and small enough to add up safely.
const LARGEST_BALANCE: Decimal = Decimal::from_parts(1_000_000_000, 0, 0, false, 0);

pub const REVIEW_OPERATION: &str = "tax.return.review";

/// A supplier credit note, as GSTR-2B names it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct NoteLink {
    pub ctin: String,
    pub number: String,
    pub date: NaiveDate,
}

/// A person's statement that the conditions for input credit are met.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Attestation {
    pub conditions: ItcConditions,
    /// Bills it does not cover.
    pub excluded: BTreeMap<Uuid, bool>,
}

/// Every decision recorded for one registration and period.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Decisions {
    /// Every sale and sales credit note of the period is in the books.
    pub sales_complete: bool,
    /// Every purchase and purchase debit note is.
    pub purchases_complete: bool,
    /// Why the zero-rate lines of a document carry no tax.
    pub outward_treatments: BTreeMap<Uuid, Nature>,
    /// Take no input credit this period, statement or not.
    pub claim_no_credit: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub itc_attestation: Option<Attestation>,
    /// The supplier's number and date of a bill that did not come through the
    /// payables intake.
    pub supplier_refs: BTreeMap<Uuid, SupplierRef>,
    /// The supplier credit note each of our debit notes answers.
    pub note_links: BTreeMap<Uuid, NoteLink>,
    /// Purchases on reverse charge whose tax was paid and is claimed.
    pub reverse_charge_credit: BTreeMap<Uuid, bool>,
    /// The credit ledger's balance when the period began.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opening_credit: Option<Heads>,
    /// Documents cancelled after a return reported them, which the person has
    /// seen.
    pub voids_acknowledged: BTreeMap<Uuid, bool>,
    /// The digest of the rounding a person accepted, by form.
    pub rounding_accepted: BTreeMap<ReturnForm, String>,
}

impl Decisions {
    pub fn is_attested(&self) -> bool {
        self.itc_attestation
            .as_ref()
            .is_some_and(|a| a.conditions.confirmed())
    }

    pub fn is_excluded(&self, header_id: &Uuid) -> bool {
        self.itc_attestation
            .as_ref()
            .is_some_and(|a| a.excluded.get(header_id) == Some(&true))
    }

    pub fn claims_reverse_charge(&self, header_id: &Uuid) -> bool {
        self.reverse_charge_credit.get(header_id) == Some(&true)
    }

    pub fn has_acknowledged(&self, header_id: &Uuid) -> bool {
        self.voids_acknowledged.get(header_id) == Some(&true)
    }

    /// The supplier's reference of a bill: the intake's own when there is one,
    /// which a decision never overrides.
    pub fn supplier_ref(&self, doc: &Reported) -> Option<SupplierRef> {
        doc.supplier_ref
            .clone()
            .or_else(|| self.supplier_refs.get(&doc.header_id).cloned())
    }

    pub fn from_value(v: &Value) -> Result<Self, CommandError> {
        serde_json::from_value(v.clone())
            .map_err(|e| invalid("changes", &format!("not a decision: {e}")))
    }

    fn check(&self) -> Result<(), CommandError> {
        if self
            .outward_treatments
            .values()
            .any(|n| *n == Nature::Taxable)
        {
            return Err(invalid(
                "outward_treatments",
                "say NIL_RATED, EXEMPT or NON_GST",
            ));
        }
        if self.opening_credit.is_some_and(|h| {
            h.has_negative() || h.map(|v| v.round_dp(4)) != h || h.total() >= LARGEST_BALANCE
        }) {
            return Err(invalid(
                "opening_credit",
                "a balance is not negative and has at most four decimal places",
            ));
        }
        let is_digest = |s: &String| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
        if !self.rounding_accepted.values().all(is_digest) {
            return Err(invalid(
                "rounding_accepted",
                "name the digest of the rounding you accept",
            ));
        }
        let bad = |s: &str| s.trim().is_empty() || s.len() > 100;
        if self.supplier_refs.values().any(|r| bad(&r.number)) {
            return Err(invalid(
                "supplier_refs",
                "a supplier invoice number is 1 to 100 characters",
            ));
        }
        if self
            .note_links
            .values()
            .any(|l| bad(&l.number) || !valid_gstin(&l.ctin))
        {
            return Err(invalid(
                "note_links",
                "name the supplier's GSTIN and the credit note's number",
            ));
        }
        Ok(())
    }

    /// Every document the decisions name.
    fn documents(&self) -> BTreeSet<Uuid> {
        let excluded = self.itc_attestation.iter().flat_map(|a| a.excluded.keys());
        self.outward_treatments
            .keys()
            .chain(self.supplier_refs.keys())
            .chain(self.note_links.keys())
            .chain(self.reverse_charge_credit.keys())
            .chain(self.voids_acknowledged.keys())
            .chain(excluded)
            .copied()
            .collect()
    }

    /// The decisions a prepared return is worked out from. Accepting its
    /// rounding changes no figure, and a GSTR-1 knows nothing of credit, so
    /// neither makes a return out of date.
    pub fn for_fingerprint(&self, form: ReturnForm) -> Self {
        let mut used = self.clone();
        used.rounding_accepted = BTreeMap::new();
        match form {
            ReturnForm::Gstr3b => used,
            ReturnForm::Gstr1 => Decisions {
                sales_complete: used.sales_complete,
                purchases_complete: used.purchases_complete,
                outward_treatments: used.outward_treatments,
                voids_acknowledged: used.voids_acknowledged,
                ..Decisions::default()
            },
        }
    }
}

/// Apply a change to a stored set: objects merge key by key, a null removes,
/// anything else replaces (RFC 7396).
pub fn merge(target: &mut Value, change: &Value) {
    let Value::Object(change) = change else {
        *target = change.clone();
        return;
    };
    if !target.is_object() {
        *target = Value::Object(Map::new());
    }
    if let Some(target) = target.as_object_mut() {
        for (key, value) in change {
            if value.is_null() {
                target.remove(key);
            } else {
                merge(target.entry(key.clone()).or_insert(Value::Null), value);
            }
        }
    }
}

/// The latest review of a period.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Review {
    /// 0 when nothing was decided yet.
    pub version: i32,
    pub decisions: Decisions,
}

pub fn digest_of(v: &Value) -> String {
    sha256_hex(&canonical_json(v))
}

async fn latest_value(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    registration_id: &Uuid,
    period: &TaxPeriod,
) -> Result<(i32, Value), CommandError> {
    let row = tx
        .query_one(stmt(
            "SELECT version, decisions::text AS decisions, decisions_digest \
             FROM tax_return_reviews \
             WHERE entity_id = $1::uuid AND registration_id = $2::uuid \
               AND period_start = $3 AND period_months = $4::smallint \
             ORDER BY version DESC LIMIT 1",
            vec![
                entity_id.to_string().into(),
                registration_id.to_string().into(),
                period.start_text().into(),
                i32::try_from(period.months()).unwrap_or_default().into(),
            ],
        ))
        .await
        .map_err(CommandError::storage)?;
    let Some(row) = row else {
        return Ok((0, json!({})));
    };
    let value: Value = serde_json::from_str(&col::<String>(&row, "decisions")?)
        .map_err(|_| CommandError::dependency("review_decode"))?;
    if digest_of(&value) != col::<String>(&row, "decisions_digest")? {
        return Err(CommandError::dependency("review_digest_mismatch"));
    }
    Ok((col(&row, "version")?, value))
}

pub async fn latest(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    registration_id: &Uuid,
    period: &TaxPeriod,
) -> Result<Review, CommandError> {
    let (version, value) = latest_value(tx, entity_id, registration_id, period).await?;
    Ok(Review {
        version,
        decisions: Decisions::from_value(&value)
            .map_err(|_| CommandError::dependency("review_decode"))?,
    })
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SaveReview {
    pub registration_id: Uuid,
    pub period_start: String,
    pub period_months: i64,
    /// The revision the person was looking at; 0 when nothing was decided.
    pub expected_version: i32,
    /// What to change in the decisions.
    pub changes: Map<String, Value>,
}

/// Every named document must be one of this entity's.
async fn check_documents(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    named: &BTreeSet<Uuid>,
) -> Result<(), CommandError> {
    if named.is_empty() {
        return Ok(());
    }
    let ids: Vec<String> = named.iter().map(Uuid::to_string).collect();
    let rows = tx
        .query_all(stmt(
            "SELECT header_id::text AS id FROM commercial_headers_v2 \
             WHERE entity_id = $1::uuid AND header_id = ANY($2::text[]::uuid[])",
            vec![entity_id.to_string().into(), ids.clone().into()],
        ))
        .await
        .map_err(CommandError::storage)?;
    let mut found = BTreeSet::new();
    for row in &rows {
        found.insert(col::<String>(row, "id")?);
    }
    match ids.iter().find(|id| !found.contains(*id)) {
        Some(id) => Err(CommandError::not_found("document", id)),
        None => Ok(()),
    }
}

async fn record(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    input: &SaveReview,
    period: &TaxPeriod,
) -> Result<Value, CommandError> {
    let entity_id = inv.context.entity_id();
    lock_entity(tx, &entity_id).await?;
    let own = registration(tx, &input.registration_id).await?;
    filing::refuse_if_filed(tx, &entity_id, &own.id, period.start()).await?;
    let (current, mut value) = latest_value(tx, &entity_id, &own.id, period).await?;
    if current != input.expected_version {
        return Err(CommandError::version_conflict("tax_return_review", own.id));
    }
    let before = Decisions::from_value(&value)?.documents();
    merge(&mut value, &Value::Object(input.changes.clone()));
    let decisions = Decisions::from_value(&value)?;
    decisions.check()?;
    let named: BTreeSet<Uuid> = decisions.documents().difference(&before).copied().collect();
    check_documents(tx, &entity_id, &named).await?;
    // Store what was understood, not what was sent.
    let value =
        serde_json::to_value(&decisions).map_err(|_| CommandError::dependency("review_encode"))?;
    let digest = digest_of(&value);
    let version = current + 1;
    tx.execute(stmt(
        "INSERT INTO tax_return_reviews \
         (entity_id, registration_id, period_start, period_months, version, decisions, \
          decisions_digest, reviewer, command_id) \
         VALUES ($1::uuid, $2::uuid, $3, $4::smallint, $5, $6::jsonb, $7, $8::uuid, $9::uuid)",
        vec![
            entity_id.to_string().into(),
            own.id.to_string().into(),
            period.start_text().into(),
            i32::try_from(period.months()).unwrap_or_default().into(),
            version.into(),
            value.to_string().into(),
            digest.clone().into(),
            inv.context.principal().id().to_string().into(),
            inv.command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(CommandError::storage)?;
    Ok(json!({
        "registration_id": own.id.to_string(),
        "period": period.label(),
        "period_start": period.start_text(),
        "period_months": period.months(),
        "version": version,
        "decisions_digest": digest,
        "changed": input.changes.keys().collect::<Vec<_>>(),
    }))
}

/// `tax.return.review`: a person's direct call only.
pub async fn save(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    key: &str,
    input: SaveReview,
) -> Result<Execution, CommandError> {
    require_person(ctx)?;
    require_configure(ctx)?;
    if input.changes.is_empty() {
        return Err(invalid("changes", "say what was decided"));
    }
    let period = TaxPeriod::parse(&input.period_start, input.period_months)?;
    let payload =
        serde_json::to_value(&input).map_err(|_| CommandError::dependency("review_encode"))?;
    let id = format!("{}:{}", input.registration_id, period.label());
    let env = envelope(ctx, REVIEW_OPERATION, key, id.clone(), payload);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let result = record(tx, &inv, &input, &period).await?;
            let id = format!("{id}:{}", result["version"]);
            Ok(recorded(
                "TAX_RETURN_REVIEW",
                "tax-return-review",
                &id,
                result,
            ))
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_merges_and_a_null_takes_back() {
        let mut stored = json!({"sales_complete": true, "outward_treatments": {"a": "EXEMPT"}});
        merge(
            &mut stored,
            &json!({"sales_complete": null, "outward_treatments": {"b": "NON_GST", "a": null}}),
        );
        assert_eq!(stored, json!({"outward_treatments": {"b": "NON_GST"}}));
        merge(&mut stored, &json!({"purchases_complete": true}));
        assert_eq!(stored["purchases_complete"], true);
    }

    #[test]
    fn a_decision_is_one_the_app_knows() {
        let id = Uuid::nil().to_string();
        let good = json!({"outward_treatments": {id.clone(): "NIL_RATED"}});
        let read = Decisions::from_value(&good).expect("decisions");
        assert!(read.check().is_ok());
        assert_eq!(
            serde_json::to_value(&read).unwrap()["sales_complete"],
            false
        );
        assert!(Decisions::from_value(&json!({"sales": true})).is_err());
        assert!(
            Decisions::from_value(&json!({"outward_treatments": {id.clone(): "NONE"}})).is_err()
        );
        let taxable = json!({"outward_treatments": {id: "TAXABLE"}});
        assert!(Decisions::from_value(&taxable).unwrap().check().is_err());
    }
}
