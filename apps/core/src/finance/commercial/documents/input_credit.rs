//! Whether the tax on a purchase may be claimed as credit
//! (`india-tax-depth` requirement 5).
//!
//! [`for_document`] decides it for every line of a bill or debit note, from
//! the input-credit rules of the pack version the line's registration is
//! pinned to (the pure decision is [`crate::tax::itc::evaluate`]). The answer
//! is stamped on the line's tax rows at issue and never decided again. It moves
//! one thing only: tax that is not creditable posts to the line's own account,
//! so it becomes part of the cost, and the totals stay as they are.
//!
//! A line that corrects an issued line takes that line's frozen answer, so a
//! debit note takes back exactly what its bill claimed. A person may state
//! another answer on the draft with a reason ([`ItcOverrideSpec`]); a model may
//! not.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::finance::commands::uow;
use crate::tax::gst::ItcEligibility;
use crate::tax::itc::{self, ItcFacts, ItcResult};
use crate::tax::scheme::{scheme_on, Scheme};

use super::draft_tax::{
    ensure_stated_by_person, load_document_facts, stated_reason, Engine, HeaderTax,
};
use super::error::DocumentError;
use super::rowutil as ru;
use super::stamp::LineTaxStamp;
use super::types::*;

/// Why a composition taxpayer claims nothing.
const COMPOSITION_REASON: &str = "composition_taxpayer";

/// The answer for one purchase line, the same for all its tax components.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineCredit {
    pub outcome: ItcEligibility,
    /// A statutory block, not a condition a person may satisfy.
    pub blocked: bool,
    /// The rule that made the line ineligible; under an override, the rule the
    /// person overrode.
    pub rule_key: Option<String>,
    pub reason: Option<String>,
    /// Rules that could have applied but lacked a fact about the line.
    pub unevaluated: Vec<String>,
    pub overridden: bool,
    pub override_reason: Option<String>,
}

impl From<ItcResult> for LineCredit {
    fn from(result: ItcResult) -> Self {
        LineCredit {
            outcome: result.outcome,
            blocked: result.blocked,
            rule_key: result.rule_key,
            reason: result.reason,
            unevaluated: result.unevaluated,
            overridden: false,
            override_reason: None,
        }
    }
}

impl LineCredit {
    fn under_composition() -> Self {
        LineCredit {
            outcome: ItcEligibility::Ineligible,
            blocked: false,
            rule_key: None,
            reason: Some(COMPOSITION_REASON.into()),
            unevaluated: vec![],
            overridden: false,
            override_reason: None,
        }
    }

    /// Only tax known to be eligible is a credit; tax nobody could review is
    /// not (requirement 5.3).
    pub fn creditable(&self) -> bool {
        self.outcome == ItcEligibility::Eligible
    }

    pub fn token(&self) -> &'static str {
        itc::outcome_token(self.outcome)
    }

    /// The person's answer in place of this one; the rule it overrides stays
    /// recorded.
    fn overridden_by(self, stated: &ItcOverrideSpec) -> Self {
        LineCredit {
            outcome: stated.outcome,
            overridden: true,
            override_reason: stated.reason.clone(),
            ..self
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "eligibility": self.token(),
            "blocked": self.blocked,
            "rule_key": self.rule_key,
            "reason": self.reason,
            "unevaluated": self.unevaluated,
            "overridden": self.overridden,
            "override_reason": self.override_reason,
        })
    }
}

/// The override a saved line holds in its `detail`.
pub fn stored_override(line: &DocumentLine) -> Option<ItcOverrideSpec> {
    let stored = line.detail.get("itc_override")?;
    let text = |key: &str| stored.get(key).and_then(Value::as_str);
    Some(ItcOverrideSpec {
        outcome: ItcOverrideSpec::parse_outcome(text("outcome")?)?,
        reason: text("reason").map(str::to_string),
    })
}

/// The `detail` a draft line is stored with: its override with the reason
/// trimmed, or an empty object.
pub fn line_detail(tax: &LineTaxIntent) -> Value {
    match &tax.itc_override {
        Some(stated) => json!({
            "itc_override": {
                "outcome": itc::outcome_token(stated.outcome),
                "reason": stated_reason(stated.reason.as_deref()),
            }
        }),
        None => json!({}),
    }
}

/// Check the overrides a draft's lines state (requirement 5.4) and note them in
/// the command's audit row. Each is on a purchase, comes from a person and has
/// a reason of at least ten characters.
pub(super) fn check_overrides(
    header_id: &Uuid,
    kind: DocumentKind,
    specs: &[DraftLineSpec],
    principal_kind: &str,
) -> Result<(), DocumentError> {
    let mut notes = Vec::new();
    for (i, spec) in specs.iter().enumerate() {
        let Some(stated) = &spec.tax.itc_override else {
            continue;
        };
        let ordinal = i + 1;
        if kind.side() != DocumentSide::Payable {
            return Err(DocumentError::forbidden(format!(
                "itc_override_on_sale:{ordinal}"
            )));
        }
        ensure_stated_by_person("itc_override", principal_kind)?;
        let reason = stated_reason(stated.reason.as_deref()).ok_or_else(|| {
            DocumentError::forbidden(format!("itc_override_reason_required:{ordinal}"))
        })?;
        notes.push(json!({
            "ordinal": ordinal,
            "outcome": itc::outcome_token(stated.outcome),
            "reason": reason,
            "principal_kind": principal_kind,
        }));
    }
    if !notes.is_empty() {
        uow::record_audit_note(&format!("itc_override:{header_id}"), Value::Array(notes));
    }
    Ok(())
}

/// The frozen answer of the issued line this one corrects. `None` when the line
/// names no taxed line of the original; `Some(None)` when it does and nothing
/// was decided for that line.
async fn mirrored(
    tx: &DatabaseTransaction,
    header: &DocumentHeader,
    line: &DocumentLine,
) -> Result<Option<Option<LineCredit>>, DocumentError> {
    let (Some(original), Some(source)) = (
        header.original_header_id,
        line.source_line_ref
            .as_deref()
            .and_then(|r| r.parse::<Uuid>().ok()),
    ) else {
        return Ok(None);
    };
    let Some(row) = tx
        .query_one(ru::stmt(
            "SELECT itc_eligibility, itc_blocked, itc_rule_key, itc_reason, \
                    itc_unevaluated::text AS itc_unevaluated, itc_overridden, \
                    itc_override_reason \
             FROM commercial_line_taxes \
             WHERE header_id = $1::uuid AND line_id = $2::uuid \
             ORDER BY component_ordinal LIMIT 1",
            vec![original.to_string().into(), source.to_string().into()],
        ))
        .await
        .map_err(DocumentError::storage)?
    else {
        return Ok(None);
    };
    let Some(token) = ru::opt_str(&row, "itc_eligibility")? else {
        return Ok(Some(None));
    };
    let outcome = outcome_of(&token)?;
    let flag = |col: &str| {
        row.try_get::<Option<bool>>("", col)
            .map_err(DocumentError::storage)
            .map(Option::unwrap_or_default)
    };
    Ok(Some(Some(LineCredit {
        outcome,
        blocked: flag("itc_blocked")?,
        rule_key: ru::opt_str(&row, "itc_rule_key")?,
        reason: ru::opt_str(&row, "itc_reason")?,
        unevaluated: ru::opt_json(&row, "itc_unevaluated")?
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default(),
        overridden: flag("itc_overridden")?,
        override_reason: ru::opt_str(&row, "itc_override_reason")?,
    })))
}

fn outcome_of(token: &str) -> Result<ItcEligibility, DocumentError> {
    match token {
        "ELIGIBLE" => Ok(ItcEligibility::Eligible),
        "INELIGIBLE" => Ok(ItcEligibility::Ineligible),
        "UNREVIEWED" => Ok(ItcEligibility::Unreviewed),
        _ => Err(DocumentError::dependency("itc_eligibility_decode")),
    }
}

/// Decide every line of a document (requirements 5.1 to 5.4), one answer per
/// line in order. A line has none when the document is not a purchase, when it
/// has no tax code of a registration, or when the registration's pinned pack
/// lists no input-credit rules: it then posts as it did before this phase.
/// `stamps` is parallel to `lines`. Under the composition scheme nothing is a
/// credit, whatever the rules, the original or a person says (requirement 6.3).
pub async fn for_document(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header: &DocumentHeader,
    lines: &[DocumentLine],
    stamps: &[LineTaxStamp],
    scheme: Scheme,
) -> Result<Vec<Option<LineCredit>>, DocumentError> {
    debug_assert_eq!(lines.len(), stamps.len());
    let purchase = header.kind.posts() && header.kind.side() == DocumentSide::Payable;
    if !purchase || stamps.iter().all(|s| s.registration_id.is_none()) {
        return Ok(vec![None; lines.len()]);
    }
    if scheme.is_composition() {
        return Ok(lines
            .iter()
            .zip(stamps)
            .map(|(line, stamp)| {
                let taxed = line.tax_code.is_some() && stamp.registration_id.is_some();
                taxed.then(LineCredit::under_composition)
            })
            .collect());
    }
    let resolver = Engine::load_resolver(tx, *entity_id).await?;
    let party = load_document_facts(tx, entity_id, header.party_id, &[])
        .await?
        .party;
    let mut out = Vec::with_capacity(lines.len());
    for (line, stamp) in lines.iter().zip(stamps) {
        let decided = match (&line.tax_code, &stamp.registration_id) {
            (Some(_), Some(registration)) => match mirrored(tx, header, line).await? {
                Some(frozen) => frozen,
                None => resolver
                    .descriptor_for(registration)
                    .and_then(|pack| pack.declared_itc_rules())
                    .map(|rules| {
                        itc::evaluate(
                            rules,
                            &ItcFacts {
                                item_category: stamp.tax_category.as_deref(),
                                hsn_sac: stamp.hsn_sac.as_deref(),
                                party_treatment: party.treatment.as_deref(),
                            },
                        )
                        .into()
                    }),
            },
            _ => None,
        };
        out.push(match (decided, stored_override(line)) {
            (Some(credit), Some(stated)) => Some(credit.overridden_by(&stated)),
            (decided, _) => decided,
        });
    }
    Ok(out)
}

/// Refuse an issue whose taxed line states an override that nothing can apply:
/// the pinned pack checks no credit, so dropping the person's answer in silence
/// would post the opposite of what they asked.
pub fn refuse_unusable_overrides(
    lines: &[DocumentLine],
    credits: &[Option<LineCredit>],
) -> Result<(), DocumentError> {
    for (line, credit) in lines.iter().zip(credits) {
        let composition = credit
            .as_ref()
            .is_some_and(|c| c.reason.as_deref() == Some(COMPOSITION_REASON));
        if composition && stored_override(line).is_some() {
            return Err(DocumentError::forbidden(format!(
                "itc_override_under_composition:{}",
                line.ordinal
            )));
        }
        if credit.is_none() && line.tax_code.is_some() && stored_override(line).is_some() {
            return Err(DocumentError::forbidden(format!(
                "itc_override_requires_pack_upgrade:{}",
                line.ordinal
            )));
        }
    }
    Ok(())
}

/// The answers a draft would issue with, for the person reviewing it.
pub async fn preview(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header: &DocumentHeader,
    lines: &[DocumentLine],
) -> Result<Vec<Option<LineCredit>>, DocumentError> {
    if header.kind.side() != DocumentSide::Payable {
        return Ok(vec![None; lines.len()]);
    }
    let items = super::stamp::load_item_tax_facts(tx, entity_id, lines).await?;
    let mut stamps = Vec::with_capacity(lines.len());
    for line in lines {
        let code = match &line.tax_code {
            Some(code) => super::tax::load_tax_code(tx, code).await?,
            None => None,
        };
        stamps.push(LineTaxStamp::for_line(
            line,
            code.as_ref(),
            line.catalog_item_id.and_then(|id| items.get(&id)),
        ));
    }
    let (date, _) = HeaderTax::from_detail(&header.detail).tax_date();
    let scheme = match super::gst_facts::registration_of(lines, &stamps) {
        Some(registration) => scheme_on(tx, &registration.to_string(), &date).await?,
        None => Scheme::Regular,
    };
    for_document(tx, entity_id, header, lines, &stamps, scheme).await
}

/// Note the overrides an issue froze, with the rule each replaced.
pub fn record_issue_audit(
    header_id: &Uuid,
    lines: &[DocumentLine],
    credits: &[Option<LineCredit>],
) {
    let notes: Vec<Value> = lines
        .iter()
        .zip(credits)
        .filter_map(|(line, credit)| {
            let credit = credit.as_ref().filter(|c| c.overridden)?;
            let mut note = credit.to_json();
            note["ordinal"] = json!(line.ordinal);
            Some(note)
        })
        .collect();
    if !notes.is_empty() {
        uow::record_audit_note(&format!("itc_issue:{header_id}"), Value::Array(notes));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(outcome: ItcEligibility, reason: Option<&str>) -> DraftLineSpec {
        DraftLineSpec {
            catalog_item_id: None,
            description: "Work".into(),
            quantity: "1".into(),
            unit_price: "10.00".into(),
            uom_code: None,
            discount_percent: None,
            tax_code: Some("GST18".into()),
            tax_mode: None,
            account_id: None,
            dimension_set_id: None,
            source_line_ref: None,
            tax: LineTaxIntent {
                itc_override: Some(ItcOverrideSpec {
                    outcome,
                    reason: reason.map(str::to_string),
                }),
                ..LineTaxIntent::default()
            },
        }
    }

    #[test]
    fn an_override_is_a_persons_on_a_purchase_with_a_reason() {
        let check = |kind, reason, who: &str| {
            check_overrides(
                &Uuid::nil(),
                kind,
                &[spec(ItcEligibility::Eligible, reason)],
                who,
            )
            .map_err(|e| e.reason().to_string())
        };
        let why = Some("The vehicle is used for driving lessons");
        assert_eq!(check(DocumentKind::Bill, why, "USER"), Ok(()));
        assert_eq!(check(DocumentKind::DebitNote, why, "USER"), Ok(()));
        assert_eq!(
            check(DocumentKind::Bill, Some("too short"), "USER"),
            Err("itc_override_reason_required:1".into())
        );
        assert_eq!(
            check(DocumentKind::Bill, None, "USER"),
            Err("itc_override_reason_required:1".into())
        );
        assert_eq!(
            check(DocumentKind::Bill, why, "SERVICE_PRINCIPAL"),
            Err("tax_input_person_only:itc_override".into())
        );
        assert_eq!(
            check(DocumentKind::Invoice, why, "USER"),
            Err("itc_override_on_sale:1".into())
        );
    }

    #[test]
    fn an_override_keeps_the_rule_it_replaced() {
        let decided = LineCredit {
            outcome: ItcEligibility::Ineligible,
            blocked: true,
            rule_key: Some("motor-vehicles".into()),
            reason: Some("motor_vehicles".into()),
            unevaluated: vec![],
            overridden: false,
            override_reason: None,
        };
        assert!(!decided.creditable());
        let stated = ItcOverrideSpec {
            outcome: ItcEligibility::Eligible,
            reason: Some("Used for driving lessons".into()),
        };
        let after = decided.clone().overridden_by(&stated);
        assert!(after.creditable() && after.overridden);
        assert_eq!(after.rule_key, decided.rule_key);
        assert_eq!(after.to_json()["eligibility"], "ELIGIBLE");
        assert_eq!(after.to_json()["rule_key"], "motor-vehicles");
    }

    #[test]
    fn a_lines_detail_is_empty_without_an_override() {
        assert_eq!(line_detail(&LineTaxIntent::default()), json!({}));
        assert_eq!(
            line_detail(&spec(ItcEligibility::Ineligible, Some("  Bought for staff use ")).tax),
            json!({"itc_override": {"outcome": "INELIGIBLE", "reason": "Bought for staff use"}})
        );
    }
}
