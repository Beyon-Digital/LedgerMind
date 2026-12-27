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

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::finance::commands::uow;
use crate::finance::commercial::master_data::types::CatalogItemKind;
use crate::render::format_money;
use crate::tax::gst::ItcEligibility;
use crate::tax::hsn;
use crate::tax::itc::{self, ItcFacts, ItcResult};
use crate::tax::scheme::{scheme_on, Scheme};

use super::calc::ChargeBasis;
use super::draft_tax::{
    ensure_stated_by_person, load_document_facts, stated_reason, Engine, HeaderTax,
};
use super::error::DocumentError;
use super::rowutil as ru;
use super::stamp::LineTaxStamp;
use super::types::*;

/// Why a composition taxpayer claims nothing.
const COMPOSITION_REASON: &str = "composition_taxpayer";
/// Why the tax on a claim's line goes to cost although no rule blocks it: only
/// the supplier's invoice finds it in GSTR-2B (`expense-credit` 7.2).
const NO_INVOICE_REASON: &str = "supplier_invoice_missing";
/// The pack whose credit is matched with GSTR-2B.
const GST_PACK: &str = "in-gst";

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

/// How a line's input tax divides between credit and cost, and the token that
/// says why. The one place both the previews and the read of an issued bill put
/// the decision into those terms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Split {
    pub claimed: Decimal,
    pub to_cost: Decimal,
    pub why: &'static str,
}

impl Split {
    /// `tax` is the line's input tax: what the supplier charged, or what the
    /// business assesses on itself. `None` means nothing was checked, and the
    /// tax posts to the input account as [`super::posting`] does.
    pub fn of(tax: Decimal, credit: Option<&LineCredit>) -> Self {
        let claims = credit.is_none_or(LineCredit::creditable);
        let (claimed, to_cost) = match claims {
            true => (tax, Decimal::ZERO),
            false => (Decimal::ZERO, tax),
        };
        let why = match credit {
            _ if tax.is_zero() => "NO_TAX",
            None => "NOT_CHECKED",
            Some(c) if c.overridden => "STATED_BY_PERSON",
            Some(c) if c.reason.as_deref() == Some(COMPOSITION_REASON) => "COMPOSITION",
            Some(c) if c.rule_key.is_some() => "RULE",
            Some(c) if c.reason.as_deref() == Some(NO_INVOICE_REASON) => "NO_SUPPLIER_INVOICE",
            Some(c) if !c.unevaluated.is_empty() => "UNDECIDED",
            Some(_) => "NO_RULE_BLOCKS",
        };
        Split {
            claimed,
            to_cost,
            why,
        }
    }
}

/// The credit frozen on the lines of an issued bill or debit note
/// (`expense-credit` requirement 5.1). `$1` entity, `$2` document.
pub const ISSUED: &str = r#"
SELECT l.line_id::text AS line_id, l.ordinal::text AS ordinal, l.description,
       l.catalog_item_id::text AS catalog_item_id, l.account_id::text AS account_id,
       l.net_amount::text AS net, t.tax_code, t.hsn_sac, t.charge_basis,
       h.currency AS document_currency, t.book_currency,
       SUM(COALESCE(t.book_tax_amount, t.tax_amount))::text AS tax,
       MIN(t.itc_eligibility) AS itc_eligibility, BOOL_OR(t.itc_blocked) AS itc_blocked,
       MIN(t.itc_rule_key) AS itc_rule_key, MIN(t.itc_reason) AS itc_reason,
       MIN(t.itc_unevaluated::text) AS itc_unevaluated,
       BOOL_OR(t.itc_overridden) AS itc_overridden,
       MIN(t.itc_override_reason) AS itc_override_reason
FROM commercial_headers_v2 h
JOIN commercial_lines_v2 l ON l.header_id = h.header_id
LEFT JOIN commercial_line_taxes t ON t.line_id = l.line_id
WHERE h.entity_id = $1::uuid AND h.header_id = $2::uuid
  AND h.document_kind IN ('BILL', 'DEBIT_NOTE') AND h.status <> 'DRAFT'
GROUP BY l.line_id, l.ordinal, l.description, l.catalog_item_id, l.account_id, l.net_amount,
         t.tax_code, t.hsn_sac, t.charge_basis, h.currency, t.book_currency
ORDER BY l.ordinal
"#;

/// The read of [`ISSUED`], with the totals.
pub async fn issued(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
) -> Result<Value, DocumentError> {
    let rows = tx
        .query_all(ru::stmt(
            ISSUED,
            vec![entity_id.to_string().into(), header_id.to_string().into()],
        ))
        .await
        .map_err(DocumentError::storage)?;
    if rows.is_empty() {
        return Err(DocumentError::not_found("issued_purchase", *header_id));
    }
    let (mut lines, mut claimed, mut to_cost) = (Vec::new(), Decimal::ZERO, Decimal::ZERO);
    // The tax is in the books' currency, the net in the document's own.
    let (mut currency, mut document_currency) = (None, String::new());
    let mut checked = false;
    for row in &rows {
        let credit = frozen(row)?;
        let tax = match ru::opt_str(row, "tax")? {
            Some(text) => text
                .parse()
                .map_err(|_| DocumentError::dependency("tax_decode"))?,
            None => Decimal::ZERO,
        };
        let split = Split::of(tax, credit.as_ref());
        claimed += split.claimed;
        to_cost += split.to_cost;
        checked |= credit.is_some();
        currency = currency.or(ru::opt_str(row, "book_currency")?);
        document_currency = ru::req_str(row, "document_currency")?;
        let net: Decimal = ru::req_str(row, "net")?
            .parse()
            .map_err(|_| DocumentError::dependency("net_decode"))?;
        lines.push(json!({
            "line_id": ru::req_str(row, "line_id")?,
            "ordinal": ru::req_i32(row, "ordinal")?,
            "description": ru::req_str(row, "description")?,
            "catalog_item_id": ru::opt_str(row, "catalog_item_id")?,
            "account_id": ru::opt_str(row, "account_id")?,
            "net": format_money(&net),
            "tax_code": ru::opt_str(row, "tax_code")?,
            "hsn_sac": ru::opt_str(row, "hsn_sac")?,
            "charge_basis": ru::opt_str(row, "charge_basis")?,
            "tax": format_money(&tax),
            "claimed": format_money(&split.claimed),
            "to_cost": format_money(&split.to_cost),
            "why": split.why,
            "input_credit": credit.map(|c| c.to_json()),
        }));
    }
    Ok(json!({
        "header_id": header_id.to_string(),
        "document_currency": document_currency,
        "currency": currency.unwrap_or(document_currency),
        "input_credit_checked": checked,
        "claimed": format_money(&claimed),
        "to_cost": format_money(&to_cost),
        "lines": lines,
    }))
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

    /// `ruled` for a line whose supplier's invoice is not known: a rule that
    /// blocks it still says so, and nothing else is claimed.
    fn without_invoice(ruled: Option<LineCredit>) -> Self {
        match ruled {
            Some(credit) if credit.rule_key.is_some() => credit,
            ruled => LineCredit {
                outcome: ItcEligibility::Ineligible,
                blocked: false,
                rule_key: None,
                reason: Some(NO_INVOICE_REASON.into()),
                unevaluated: ruled.map(|c| c.unevaluated).unwrap_or_default(),
                overridden: false,
                override_reason: None,
            },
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

/// Whether a line is what somebody else's paper says (an expense claim): the
/// document's party is who is owed the money, not who supplied it.
fn is_attested(line: &DocumentLine) -> bool {
    line.tax_determination
        .as_ref()
        .and_then(|record| record.get("outcome"))
        .and_then(Value::as_str)
        == Some("attested")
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

/// The HSN or SAC code a saved line states for itself, having no item.
pub fn stored_code(line: &DocumentLine) -> Option<String> {
    let code = line.detail.get("hsn_sac")?.as_str()?;
    Some(code.to_string())
}

/// The supplier's invoice a saved line holds.
pub fn stored_invoice(line: &DocumentLine) -> Option<SupplierInvoice> {
    serde_json::from_value(line.detail.get("supplier_invoice")?.clone()).ok()
}

/// The `detail` a draft line is stored with: its override with the reason
/// trimmed, the code and the supplier's invoice it states, or an empty object.
pub fn line_detail(tax: &LineTaxIntent) -> Value {
    let mut detail = json!({});
    if let Some(stated) = &tax.itc_override {
        detail["itc_override"] = json!({
            "outcome": itc::outcome_token(stated.outcome),
            "reason": stated_reason(stated.reason.as_deref()),
        });
    }
    if let Some(code) = &tax.hsn_sac {
        detail["hsn_sac"] = json!(code);
    }
    if let Some(invoice) = &tax.supplier_invoice {
        detail["supplier_invoice"] = json!(invoice);
    }
    detail
}

/// Whether a line may state this code (`expense-credit` requirements 1.1 and
/// 1.2), or why not.
pub fn check_code(item: Option<Uuid>, code: Option<&str>) -> Result<(), &'static str> {
    let Some(code) = code else { return Ok(()) };
    if item.is_some() {
        return Err("item_or_code_not_both");
    }
    let kind = match hsn::is_service_code(code) {
        true => CatalogItemKind::Service,
        false => CatalogItemKind::Good,
    };
    hsn::validate_code(kind, code)
}

/// [`check_code`] for every line of a draft. Only a purchase states a code: a
/// sale is classified by its item.
pub(super) fn check_codes(
    kind: DocumentKind,
    specs: &[DraftLineSpec],
) -> Result<(), DocumentError> {
    for (i, spec) in specs.iter().enumerate() {
        let code = spec.tax.hsn_sac.as_deref();
        let refused = match code.is_some() && kind.side() != DocumentSide::Payable {
            true => Err("hsn_sac_on_sale"),
            false => check_code(spec.catalog_item_id, code),
        };
        refused.map_err(|why| DocumentError::forbidden(format!("{why}:{}", i + 1)))?;
    }
    Ok(())
}

/// Check the overrides a draft's lines state (requirement 5.4) and note them in
/// the command's audit row. Each is on a purchase, comes from a person and has
/// a reason of at least ten characters.
pub fn check_overrides(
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

/// The parts of a document its credit depends on. A preview has them before
/// there is a document.
#[derive(Debug, Clone, Copy)]
pub struct Purchase {
    pub kind: DocumentKind,
    pub party_id: Option<Uuid>,
    pub original_header_id: Option<Uuid>,
}

impl Purchase {
    fn of(header: &DocumentHeader) -> Self {
        Purchase {
            kind: header.kind,
            party_id: header.party_id,
            original_header_id: header.original_header_id,
        }
    }
}

/// The frozen answer of the issued line this one corrects. `None` when the line
/// names no taxed line of the original; `Some(None)` when it does and nothing
/// was decided for that line.
async fn mirrored(
    tx: &DatabaseTransaction,
    of: &Purchase,
    line: &DocumentLine,
) -> Result<Option<Option<LineCredit>>, DocumentError> {
    let (Some(original), Some(source)) = (
        of.original_header_id,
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
    frozen(&row).map(Some)
}

/// The answer an issue froze on a tax row, `None` when nothing was decided.
fn frozen(row: &sea_orm::QueryResult) -> Result<Option<LineCredit>, DocumentError> {
    let Some(token) = ru::opt_str(row, "itc_eligibility")? else {
        return Ok(None);
    };
    let flag = |col: &str| {
        row.try_get::<Option<bool>>("", col)
            .map_err(DocumentError::storage)
            .map(Option::unwrap_or_default)
    };
    Ok(Some(LineCredit {
        outcome: outcome_of(&token)?,
        blocked: flag("itc_blocked")?,
        rule_key: ru::opt_str(row, "itc_rule_key")?,
        reason: ru::opt_str(row, "itc_reason")?,
        unevaluated: ru::opt_json(row, "itc_unevaluated")?
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default(),
        overridden: flag("itc_overridden")?,
        override_reason: ru::opt_str(row, "itc_override_reason")?,
    }))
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
    decide(tx, entity_id, &Purchase::of(header), lines, stamps, scheme).await
}

async fn decide(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    of: &Purchase,
    lines: &[DocumentLine],
    stamps: &[LineTaxStamp],
    scheme: Scheme,
) -> Result<Vec<Option<LineCredit>>, DocumentError> {
    debug_assert_eq!(lines.len(), stamps.len());
    let purchase = of.kind.posts() && of.kind.side() == DocumentSide::Payable;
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
    let party = load_document_facts(tx, entity_id, of.party_id, &[])
        .await?
        .party;
    let mut out = Vec::with_capacity(lines.len());
    for (line, stamp) in lines.iter().zip(stamps) {
        let decided = match (&line.tax_code, &stamp.registration_id) {
            (Some(code), Some(registration)) => match mirrored(tx, of, line).await? {
                Some(frozen) => frozen,
                None => {
                    let pack = resolver.descriptor_for(registration);
                    let ruled = pack.and_then(|p| p.declared_itc_rules()).map(|rules| {
                        let facts = ItcFacts {
                            item_category: stamp.tax_category.as_deref(),
                            hsn_sac: stamp.hsn_sac.as_deref(),
                            // How the supplier of an attested line is registered
                            // is not known here.
                            party_treatment: party
                                .treatment
                                .as_deref()
                                .filter(|_| !is_attested(line)),
                        };
                        LineCredit::from(itc::evaluate(rules, &facts))
                    });
                    let is_unknown = is_attested(line)
                        && stored_invoice(line).is_none()
                        && pack.is_some_and(|p| p.pack_id == GST_PACK);
                    // Tax the business assesses on itself needs no invoice of a
                    // registered supplier.
                    match is_unknown && !is_self_assessed(tx, code).await? {
                        true => {
                            // A person who overrides a rule still has no invoice
                            // to claim the tax on, which is what is refused.
                            let claims = stored_override(line)
                                .is_some_and(|o| o.outcome == ItcEligibility::Eligible);
                            Some(LineCredit::without_invoice(ruled.filter(|_| !claims)))
                        }
                        false => ruled,
                    }
                }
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

async fn is_self_assessed(tx: &DatabaseTransaction, code: &str) -> Result<bool, DocumentError> {
    let code = super::tax::load_tax_code(tx, code).await?;
    Ok(code.is_some_and(|c| c.charge_basis() == ChargeBasis::ReverseCharge))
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
        // A person may say what a purchase was for, not that a supplier nobody
        // named has reported it.
        let without_invoice = credit
            .as_ref()
            .is_some_and(|c| c.reason.as_deref() == Some(NO_INVOICE_REASON) && c.creditable());
        if without_invoice {
            return Err(DocumentError::forbidden(format!(
                "itc_override_needs_supplier_invoice:{}",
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
    let (date, _) = HeaderTax::from_detail(&header.detail)
        .tax_date(tx, entity_id)
        .await?;
    preview_on(tx, entity_id, &Purchase::of(header), lines, &date).await
}

/// [`preview`] for lines that need no saved document, on a tax date.
pub(super) async fn preview_on(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    of: &Purchase,
    lines: &[DocumentLine],
    date: &str,
) -> Result<Vec<Option<LineCredit>>, DocumentError> {
    if of.kind.side() != DocumentSide::Payable {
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
    let scheme = match super::gst_facts::registration_of(lines, &stamps) {
        Some(registration) => scheme_on(tx, &registration.to_string(), date).await?,
        None => Scheme::Regular,
    };
    decide(tx, entity_id, of, lines, &stamps, scheme).await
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
    fn a_code_is_a_purchase_lines_own_and_a_real_one() {
        let check = |kind, item: Option<Uuid>, code: &str| {
            let mut line = spec(ItcEligibility::Eligible, None);
            line.catalog_item_id = item;
            line.tax.hsn_sac = Some(code.into());
            check_codes(kind, &[line]).map_err(|e| e.reason().to_string())
        };
        assert_eq!(check(DocumentKind::Bill, None, "8703"), Ok(()));
        assert_eq!(check(DocumentKind::Bill, None, "996331"), Ok(()));
        assert_eq!(
            check(DocumentKind::Bill, Some(Uuid::nil()), "8703"),
            Err("item_or_code_not_both:1".into())
        );
        assert_eq!(
            check(DocumentKind::Bill, None, "87"),
            Err("invalid_hsn_sac:1".into())
        );
        assert_eq!(
            check(DocumentKind::Invoice, None, "8703"),
            Err("hsn_sac_on_sale:1".into())
        );
    }

    /// Requirement 7.2 of `expense-credit`: without the supplier's invoice the
    /// tax is cost, for that reason unless a rule already gives one.
    #[test]
    fn a_claim_without_its_suppliers_invoice_is_cost() {
        let tax = Decimal::from(180);
        let ruled = |rule: Option<&str>, unevaluated: &[&str]| LineCredit {
            outcome: match rule {
                Some(_) => ItcEligibility::Ineligible,
                None => ItcEligibility::Eligible,
            },
            blocked: rule.is_some(),
            rule_key: rule.map(str::to_string),
            reason: rule.map(str::to_string),
            unevaluated: unevaluated.iter().map(|k| k.to_string()).collect(),
            overridden: false,
            override_reason: None,
        };
        for (from, why) in [
            (None, "NO_SUPPLIER_INVOICE"),
            (Some(ruled(None, &[])), "NO_SUPPLIER_INVOICE"),
            (
                Some(ruled(None, &["motor-vehicles"])),
                "NO_SUPPLIER_INVOICE",
            ),
            (Some(ruled(Some("motor-vehicles"), &[])), "RULE"),
        ] {
            let split = Split::of(tax, Some(&LineCredit::without_invoice(from)));
            assert_eq!((split.claimed, split.to_cost), (Decimal::ZERO, tax));
            assert_eq!(split.why, why);
        }
    }

    #[test]
    fn tax_divides_whole_and_says_why() {
        let tax = Decimal::new(1_800_000, 4);
        let of = |outcome, rule: Option<&str>, missing: Vec<String>, stated: bool| LineCredit {
            outcome,
            blocked: rule.is_some(),
            rule_key: rule.map(str::to_string),
            reason: None,
            unevaluated: missing,
            overridden: stated,
            override_reason: None,
        };
        let eligible = of(ItcEligibility::Eligible, None, vec![], false);
        let blocked = of(
            ItcEligibility::Ineligible,
            Some("motor-vehicles"),
            vec![],
            false,
        );
        let unknown = of(itc::UNDECIDED, None, vec!["motor-vehicles".into()], false);
        let stated = of(
            ItcEligibility::Eligible,
            Some("motor-vehicles"),
            vec![],
            true,
        );
        for (credit, claims, why) in [
            (None, true, "NOT_CHECKED"),
            (Some(&eligible), true, "NO_RULE_BLOCKS"),
            (Some(&blocked), false, "RULE"),
            (Some(&unknown), unknown.creditable(), "UNDECIDED"),
            (Some(&stated), true, "STATED_BY_PERSON"),
            (Some(&LineCredit::under_composition()), false, "COMPOSITION"),
        ] {
            let split = Split::of(tax, credit);
            assert_eq!(split.claimed + split.to_cost, tax, "{why}");
            assert_eq!(split.claimed == tax, claims, "{why}");
            assert_eq!(split.why, why);
        }
        assert_eq!(Split::of(Decimal::ZERO, Some(&blocked)).why, "NO_TAX");
    }

    #[test]
    fn a_lines_detail_is_empty_without_an_override() {
        assert_eq!(line_detail(&LineTaxIntent::default()), json!({}));
        assert_eq!(
            line_detail(&spec(ItcEligibility::Ineligible, Some("  Bought for staff use ")).tax),
            json!({"itc_override": {"outcome": "INELIGIBLE", "reason": "Bought for staff use"}})
        );
        let coded = LineTaxIntent {
            hsn_sac: Some("8703".into()),
            ..LineTaxIntent::default()
        };
        assert_eq!(line_detail(&coded), json!({"hsn_sac": "8703"}));
    }
}
