//! Tax pack descriptors — versioned, jurisdiction-parameterized definitions
//! of a tax system (rates, component splits, account roles) bundled into the
//! binary as JSON. A pack materializes ordinary [`TaxCode`] rows on enable,
//! so every pack computes and posts through the audited engine unchanged.
//!
//! Descriptor schema (JSON): `pack_id`, `version`, `display_name`,
//! `provider` (optional code-provider id), `registration_label`,
//! `account_roles[]`, `jurisdictions[]` — each jurisdiction carries `codes[]`
//! templates where `{j}` in `code` is replaced by the jurisdiction id
//! (e.g. `VAT-{j}-STD` → `VAT-DE-STD`).

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use crate::tax::itc::{self, ItcRule};
use crate::tax::rcm::{self, RcmRule};
use crate::tax::returns::rules::{self as return_rules, DueRule, ReturnFile};
use crate::tax::types::{TaxCode, TaxCodeSpec, TaxComponentSpec};
use crate::tax::withholding::{validate_sections, Section};

/// Error when parsing or validating a bundled pack descriptor.
#[derive(Debug)]
pub struct PackError(pub String);

impl std::fmt::Display for PackError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for PackError {}

/// Declarative applicability rule — every present key must match the resolved
/// supply context for the code to be suggested. `None`/absent = matches all.
///
/// A key constrains the result only when the caller supplied the matching
/// fact: an unknown fact never removes a template, a known fact that fails
/// the rule does (see [`crate::tax::provider::rule_applies`]).
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AppliesWhen {
    /// `domestic` | `intra_state` | `inter_state` | `export` — the place of
    /// supply, classified from the two parties' country and region.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supply: Option<String>,
    /// `OUTPUT` | `INPUT`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<String>,
    /// Item categories (lowercase slugs) the template is limited to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_category: Option<Vec<String>>,
    /// Item categories the template never applies to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_item_category: Option<Vec<String>>,
    /// Counterparty treatments the template is limited to
    /// (`registered`, `unregistered`, `composition`, `sez`, `overseas`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub party_treatment: Option<Vec<String>>,
    /// `true`: the template is the reverse-charge treatment; `false`: it is
    /// the ordinary treatment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reverse_charge: Option<bool>,
    /// `regular` | `composition` — the workspace's own scheme as a supplier
    /// on the document date. Known only on outward lines: on purchases the
    /// fact is unknown and this key removes nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home_scheme: Option<Vec<String>>,
}

/// Schemes a determination rule may name for the workspace as a supplier.
pub const HOME_SCHEMES: &[&str] = &["regular", "composition"];
/// Counterparty treatments a determination rule may name.
pub const PARTY_TREATMENTS: &[&str] = &[
    "registered",
    "unregistered",
    "composition",
    "sez",
    "overseas",
];
/// Supply classifications a determination rule may name.
pub const SUPPLIES: &[&str] = &["domestic", "intra_state", "inter_state", "export"];

pub(crate) fn is_category_slug(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 48
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

/// One component inside a code template — `account_role` resolves to a chart
/// account through the registration's `account_map` at enable time.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ComponentTemplate {
    pub name: String,
    /// Decimal percent string (`"9"` ⇒ 9%).
    pub rate: String,
    /// Role key into the pack's `account_roles`.
    pub account_role: String,
    /// Role of the `ASSET` account the component posts to when the code is
    /// applied in the `INPUT` direction (recoverable tax on purchases).
    /// Absent: the component keeps one account in both directions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_account_role: Option<String>,
    /// Role of the account that receives the self-assessed amount opposite
    /// `account_role` (the payable): used only by reverse-charge codes, where
    /// the recipient owes the tax and claims it as input credit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset_account_role: Option<String>,
    #[serde(default)]
    pub compound: bool,
}

/// A code template inside a jurisdiction. `code` may embed `{j}` which is
/// replaced by the jurisdiction id at materialization.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CodeTemplate {
    pub code: String,
    pub name: String,
    #[serde(default)]
    pub inclusive: bool,
    /// First date (YYYY-MM-DD) this code is valid for; `None` = unbounded.
    #[serde(default)]
    pub effective_from: Option<String>,
    /// Last date this code is valid for; `None` = unbounded.
    #[serde(default)]
    pub effective_to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applies_when: Option<AppliesWhen>,
    pub components: Vec<ComponentTemplate>,
}

/// A chart-account role the pack needs (e.g. `CGST_PAYABLE`). `suggested_*`
/// fields seed the account automatically when the tenant's `account_map`
/// doesn't override the role.
#[derive(Debug, Clone, PartialEq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct AccountRole {
    pub role: String,
    pub suggested_number: String,
    pub suggested_name: String,
    /// `ASSET` (recoverable/input tax) or `LIABILITY` (payable/output tax).
    pub account_type: String,
}

/// One jurisdiction inside a pack — the codes a tenant gets when registering
/// the pack for that jurisdiction.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JurisdictionSpec {
    /// Jurisdiction id — ISO-3166-1 alpha-2 (`DE`), or `US-CA` style
    /// subdivision codes.
    pub id: String,
    pub name: String,
    pub codes: Vec<CodeTemplate>,
}

/// The value a consignment must exceed to need an e-way bill.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EwaybillThreshold {
    /// Rupees as decimal text.
    pub amount: String,
    pub source_ref: String,
}

impl EwaybillThreshold {
    fn validate(&self, pack: &str) -> Result<(), PackError> {
        let bad = |what: &str| PackError(format!("pack {pack}: e-way bill threshold: {what}"));
        let amount: Decimal = self
            .amount
            .trim()
            .parse()
            .map_err(|_| bad("the amount is not a decimal"))?;
        if amount <= Decimal::ZERO || amount.normalize().scale() > 4 {
            return Err(bad("the amount is out of domain"));
        }
        let source = self.source_ref.trim();
        if source.is_empty() || source.chars().count() > 256 {
            return Err(bad("source_ref must be 1 to 256 characters"));
        }
        Ok(())
    }
}

/// A complete tax pack descriptor.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PackDescriptor {
    pub pack_id: String,
    /// Pack content version — pinned on the registration at enable time.
    pub version: String,
    pub display_name: String,
    /// Optional Tier-B code provider id — names a registered provider whose
    /// `resolve` overrides the pack's default `applies_when` matching.
    #[serde(default)]
    pub provider: Option<String>,
    /// Label for the registration-number field (e.g. `GSTIN`, `VAT ID`).
    pub registration_label: String,
    #[serde(default)]
    pub registration_hint: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
    /// When true the pack's rates are base/statewide figures only — callers
    /// should surface that combined/local rates may differ.
    #[serde(default)]
    pub approximate: bool,
    pub account_roles: Vec<AccountRole>,
    /// Supplies on which the recipient pays the tax. Absent or empty: the
    /// version knows nothing of reverse charge and behaves as it always did.
    #[serde(default)]
    pub rcm_rules: Vec<RcmRule>,
    /// Rules that make input tax ineligible. Absent or empty: eligibility is
    /// not checked.
    #[serde(default)]
    pub itc_rules: Vec<ItcRule>,
    /// Turnover rates of the composition scheme, by category and window.
    #[serde(default)]
    pub composition_rates: Vec<CompositionRate>,
    /// The consignment value above which goods need an e-way bill. Absent: the
    /// version does not know it, and an export says nothing about it.
    #[serde(default)]
    pub ewaybill_threshold: Option<EwaybillThreshold>,
    /// When each return form is due. Absent: the version knows no due dates,
    /// and a calendar shows none.
    #[serde(default)]
    pub return_due_rules: Vec<DueRule>,
    /// The published file formats returns are read and written in.
    #[serde(default)]
    pub return_files: Vec<ReturnFile>,
    /// What the pack holds: tax codes, or withholding sections.
    #[serde(default)]
    pub pack_type: PackType,
    /// The sections of a withholding pack.
    #[serde(default)]
    pub withholding_sections: Vec<Section>,
    pub jurisdictions: Vec<JurisdictionSpec>,
}

/// What a pack holds. A withholding pack has sections and no tax codes, so a
/// section can never be chosen as a line's tax.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PackType {
    #[default]
    Tax,
    Withholding,
}

impl PackType {
    pub fn as_str(&self) -> &'static str {
        match self {
            PackType::Tax => "tax",
            PackType::Withholding => "withholding",
        }
    }
}

/// Composition categories a rate may name.
pub const COMPOSITION_CATEGORIES: &[&str] = &["manufacturer", "trader", "restaurant", "services"];

/// The composition-scheme tax rate on turnover for one category over a
/// window.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CompositionRate {
    /// One of [`COMPOSITION_CATEGORIES`].
    pub category: String,
    /// Decimal percent string (`"1"` for 1%), the total of the CGST and SGST
    /// shares.
    pub rate: String,
    /// First date (YYYY-MM-DD) the rate is in force; `None` = unbounded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_from: Option<String>,
    /// Last date the rate is in force; `None` = unbounded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_to: Option<String>,
    /// The rule or notification the rate restates.
    pub source_ref: String,
}

impl PackDescriptor {
    /// The pack's reverse-charge rules, or `None` when the version declares
    /// none (the shape [`rcm::reverse_charge`] takes).
    pub fn declared_rcm_rules(&self) -> Option<&[RcmRule]> {
        (!self.rcm_rules.is_empty()).then_some(self.rcm_rules.as_slice())
    }

    /// The pack's input-credit rules, or `None` when the version declares
    /// none (eligibility is then not checked).
    pub fn declared_itc_rules(&self) -> Option<&[ItcRule]> {
        (!self.itc_rules.is_empty()).then_some(self.itc_rules.as_slice())
    }

    /// The jurisdiction entry for `id`, e.g. `"DE"` or `"US-CA"`.
    pub fn jurisdiction(&self, id: &str) -> Option<&JurisdictionSpec> {
        self.jurisdictions.iter().find(|j| j.id == id)
    }

    /// The file format pinned under `key`, when the version pins one.
    pub fn return_file(&self, key: &str) -> Option<&ReturnFile> {
        self.return_files.iter().find(|f| f.key == key)
    }

    pub fn role(&self, role: &str) -> Option<&AccountRole> {
        self.account_roles.iter().find(|r| r.role == role)
    }
}

/// Whether the descriptor chooses a rate from the item's category: at least
/// one code template carries an `item_category` rule. A registration pinned
/// to such a version is a determining registration (the glossary of the
/// `india-tax-determination` spec); every other pack leaves the document's
/// tax code to the caller.
pub fn declares_rate_selection(pack: &PackDescriptor) -> bool {
    pack.jurisdictions.iter().flat_map(|j| &j.codes).any(|t| {
        t.applies_when
            .as_ref()
            .is_some_and(|a| a.item_category.is_some())
    })
}

fn validate_date(field: &str, value: &str) -> Result<(), PackError> {
    let ok = chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .is_ok_and(|d| d.format("%Y-%m-%d").to_string() == value);
    if !ok {
        return Err(PackError(format!("{field} '{value}' is not YYYY-MM-DD")));
    }
    Ok(())
}

fn validate_applies_when(pack: &str, code: &str, a: &AppliesWhen) -> Result<(), PackError> {
    let bad = |what: String| PackError(format!("pack {pack}: code '{code}': {what}"));
    if let Some(s) = &a.supply {
        if !SUPPLIES.contains(&s.as_str()) {
            return Err(bad(format!("supply '{s}' is not one of {SUPPLIES:?}")));
        }
    }
    if let Some(d) = &a.direction {
        if d != "OUTPUT" && d != "INPUT" {
            return Err(bad(format!("direction '{d}' is not OUTPUT|INPUT")));
        }
    }
    for (field, list) in [
        ("item_category", &a.item_category),
        ("not_item_category", &a.not_item_category),
    ] {
        if let Some(list) = list {
            if list.is_empty() || list.iter().any(|c| !is_category_slug(c)) {
                return Err(bad(format!("{field} must list lowercase category slugs")));
            }
        }
    }
    if let Some(list) = &a.party_treatment {
        if list.is_empty() || list.iter().any(|p| !PARTY_TREATMENTS.contains(&p.as_str())) {
            return Err(bad(format!(
                "party_treatment must list values of {PARTY_TREATMENTS:?}"
            )));
        }
    }
    if let Some(list) = &a.home_scheme {
        if list.is_empty() || list.iter().any(|s| !HOME_SCHEMES.contains(&s.as_str())) {
            return Err(bad(format!(
                "home_scheme must list values of {HOME_SCHEMES:?}"
            )));
        }
    }
    Ok(())
}

/// The composition rates of a pack: a known category, a decimal percent in
/// the engine's domain, ordered windows, a source, and no two windows of one
/// category overlapping.
fn validate_composition_rates(pack: &str, rates: &[CompositionRate]) -> Result<(), PackError> {
    let bad = |category: &str, what: String| {
        PackError(format!(
            "pack {pack}: composition rate '{category}': {what}"
        ))
    };
    let mut by_category: HashMap<&str, Vec<(&str, &str)>> = HashMap::new();
    for r in rates {
        if !COMPOSITION_CATEGORIES.contains(&r.category.as_str()) {
            return Err(bad(
                &r.category,
                format!("category is not one of {COMPOSITION_CATEGORIES:?}"),
            ));
        }
        let rate: Decimal = r
            .rate
            .trim()
            .parse()
            .map_err(|_| bad(&r.category, format!("rate '{}' is not a decimal", r.rate)))?;
        if rate < Decimal::ZERO || !crate::tax::compute::in_domain(rate) {
            return Err(bad(&r.category, "rate out of domain".into()));
        }
        if let Some(d) = &r.effective_from {
            validate_date("effective_from", d)?;
        }
        if let Some(d) = &r.effective_to {
            validate_date("effective_to", d)?;
        }
        if let (Some(from), Some(to)) = (&r.effective_from, &r.effective_to) {
            if from > to {
                return Err(bad(&r.category, "inverted effective window".into()));
            }
        }
        let source = r.source_ref.trim();
        if source.is_empty() || source.chars().count() > 256 {
            return Err(bad(
                &r.category,
                "source_ref must be 1 to 256 characters".into(),
            ));
        }
        by_category.entry(r.category.as_str()).or_default().push((
            r.effective_from.as_deref().unwrap_or("0000-00-00"),
            r.effective_to.as_deref().unwrap_or("9999-99-99"),
        ));
    }
    for (category, mut windows) in by_category {
        windows.sort_unstable();
        if windows.windows(2).any(|w| w[1].0 <= w[0].1) {
            return Err(bad(category, "two rates overlap in time".into()));
        }
    }
    Ok(())
}

/// Structural validation for a descriptor — runs at startup registration and
/// in the per-pack test. Anything failing here is a bad pack file, not bad
/// input; pack errors are authoring defects.
pub fn validate_pack(pack: &PackDescriptor) -> Result<(), PackError> {
    if pack.pack_id.trim().is_empty() {
        return Err(PackError("pack_id must not be empty".into()));
    }
    if pack.version.trim().is_empty() {
        return Err(PackError(format!(
            "pack {}: version must not be empty",
            pack.pack_id
        )));
    }
    let roles: std::collections::HashSet<&str> =
        pack.account_roles.iter().map(|r| r.role.as_str()).collect();
    if roles.len() != pack.account_roles.len() {
        return Err(PackError(format!(
            "pack {}: duplicate account_role",
            pack.pack_id
        )));
    }
    for r in &pack.account_roles {
        if r.role.trim().is_empty()
            || r.suggested_number.trim().is_empty()
            || r.suggested_name.trim().is_empty()
        {
            return Err(PackError(format!(
                "pack {}: account role has an empty field",
                pack.pack_id
            )));
        }
        match r.account_type.as_str() {
            "ASSET" | "LIABILITY" => {}
            other => {
                return Err(PackError(format!(
                    "pack {}: role {} has account_type '{other}' (expected ASSET|LIABILITY)",
                    pack.pack_id, r.role
                )))
            }
        }
    }
    let jurisdiction_ids: std::collections::HashSet<&str> =
        pack.jurisdictions.iter().map(|j| j.id.as_str()).collect();
    if jurisdiction_ids.len() != pack.jurisdictions.len() {
        return Err(PackError(format!(
            "pack {}: duplicate jurisdiction id",
            pack.pack_id
        )));
    }
    if pack.jurisdictions.is_empty() {
        return Err(PackError(format!(
            "pack {}: no jurisdictions",
            pack.pack_id
        )));
    }
    match pack.pack_type {
        PackType::Withholding => {
            if pack.jurisdictions.iter().any(|j| !j.codes.is_empty())
                || !pack.rcm_rules.is_empty()
                || !pack.itc_rules.is_empty()
                || !pack.composition_rates.is_empty()
                || pack.ewaybill_threshold.is_some()
                || !pack.return_due_rules.is_empty()
                || !pack.return_files.is_empty()
            {
                return Err(PackError(format!(
                    "pack {}: a withholding pack holds sections only",
                    pack.pack_id
                )));
            }
            return validate_sections(
                &pack.pack_id,
                &pack.account_roles,
                &pack.withholding_sections,
            );
        }
        PackType::Tax if !pack.withholding_sections.is_empty() => {
            return Err(PackError(format!(
                "pack {}: only a withholding pack holds sections",
                pack.pack_id
            )));
        }
        PackType::Tax => {}
    }
    for j in &pack.jurisdictions {
        if j.codes.is_empty() {
            return Err(PackError(format!(
                "pack {}: jurisdiction {} has no codes",
                pack.pack_id, j.id
            )));
        }
        let mut seen = std::collections::HashSet::new();
        for t in &j.codes {
            let code = t.code.replace("{j}", &j.id);
            if code.trim().is_empty() || code.chars().count() > 31 {
                return Err(PackError(format!(
                    "pack {}: code '{}' is empty or exceeds 31 chars",
                    pack.pack_id, t.code
                )));
            }
            if !seen.insert(code.clone()) {
                return Err(PackError(format!(
                    "pack {}: duplicate code '{code}'",
                    pack.pack_id
                )));
            }
            if let Some(d) = &t.effective_from {
                validate_date("effective_from", d)?;
            }
            if let Some(d) = &t.effective_to {
                validate_date("effective_to", d)?;
            }
            if let (Some(from), Some(to)) = (&t.effective_from, &t.effective_to) {
                if from > to {
                    return Err(PackError(format!(
                        "pack {}: code '{code}' has an inverted effective window",
                        pack.pack_id
                    )));
                }
            }
            if let Some(a) = &t.applies_when {
                validate_applies_when(&pack.pack_id, &code, a)?;
            }
            if t.components.is_empty() {
                return Err(PackError(format!(
                    "pack {}: code '{code}' has no components",
                    pack.pack_id
                )));
            }
            let reverse_charge = t
                .applies_when
                .as_ref()
                .is_some_and(|a| a.reverse_charge == Some(true));
            let on_purchases = t
                .applies_when
                .as_ref()
                .is_some_and(|a| a.direction.as_deref() == Some("INPUT"));
            if reverse_charge && t.inclusive {
                return Err(PackError(format!(
                    "pack {}: reverse-charge code '{code}' cannot be priced inclusive of tax",
                    pack.pack_id
                )));
            }
            for c in &t.components {
                if !roles.contains(c.account_role.as_str()) {
                    return Err(PackError(format!(
                        "pack {}: code '{code}' references undeclared role '{}'",
                        pack.pack_id, c.account_role
                    )));
                }
                match &c.offset_account_role {
                    Some(offset) if !roles.contains(offset.as_str()) => {
                        return Err(PackError(format!(
                            "pack {}: code '{code}' names undeclared offset role '{offset}'",
                            pack.pack_id
                        )));
                    }
                    Some(_) if !reverse_charge => {
                        return Err(PackError(format!(
                            "pack {}: code '{code}' names an offset role but is not a \
                             reverse-charge code",
                            pack.pack_id
                        )));
                    }
                    None if reverse_charge && on_purchases => {
                        return Err(PackError(format!(
                            "pack {}: reverse-charge purchase code '{code}' component '{}' \
                             needs an offset role",
                            pack.pack_id, c.name
                        )));
                    }
                    _ => {}
                }
                if let Some(input) = &c.input_account_role {
                    let declared_asset =
                        pack.role(input).is_some_and(|r| r.account_type == "ASSET");
                    if !declared_asset {
                        return Err(PackError(format!(
                            "pack {}: input role '{input}' must be a declared ASSET role",
                            pack.pack_id
                        )));
                    }
                }
                let rate: Decimal = c.rate.trim().parse().map_err(|_| {
                    PackError(format!(
                        "pack {}: code '{code}' component '{}' rate '{}' is not a decimal",
                        pack.pack_id, c.name, c.rate
                    ))
                })?;
                if rate < Decimal::ZERO || !crate::tax::compute::in_domain(rate) {
                    return Err(PackError(format!(
                        "pack {}: code '{code}' component '{}' rate out of domain",
                        pack.pack_id, c.name
                    )));
                }
            }
        }
    }
    rcm::validate_rules(&pack.pack_id, &pack.rcm_rules)?;
    itc::validate_rules(&pack.pack_id, &pack.itc_rules)?;
    validate_composition_rates(&pack.pack_id, &pack.composition_rates)?;
    if let Some(threshold) = &pack.ewaybill_threshold {
        threshold.validate(&pack.pack_id)?;
    }
    return_rules::validate(&pack.pack_id, &pack.return_due_rules, &pack.return_files)?;
    Ok(())
}

/// Whether a code template is effective on `document_date` (`YYYY-MM-DD`).
/// Absent window bounds are always open.
pub(crate) fn template_effective_on(t: &CodeTemplate, document_date: &str) -> bool {
    if let Some(from) = &t.effective_from {
        if document_date < from.as_str() {
            return false;
        }
    }
    if let Some(to) = &t.effective_to {
        if document_date > to.as_str() {
            return false;
        }
    }
    true
}

/// Instantiate a pack's jurisdiction codes into tenant-ready
/// [`TaxCodeSpec`]s — `account_map` maps role → `account_number`. Missing map
/// entries fall back to the role's `suggested_number`.
///
/// `document_date` filters templates to their `effective_from/to` window when
/// Some; `None` keeps every template (codes may carry a window themselves).
pub fn materialize(
    pack: &PackDescriptor,
    jurisdiction: &str,
    account_map: &HashMap<String, String>,
    document_date: Option<&str>,
) -> Result<Vec<TaxCodeSpec>, PackError> {
    if let Some(d) = document_date {
        validate_date("document_date", d)?;
    }
    let spec = pack.jurisdiction(jurisdiction).ok_or_else(|| {
        PackError(format!(
            "pack {} has no jurisdiction '{jurisdiction}'",
            pack.pack_id
        ))
    })?;
    let mut out = Vec::with_capacity(spec.codes.len());
    for t in &spec.codes {
        if let Some(d) = document_date {
            if !template_effective_on(t, d) {
                continue;
            }
        }
        let code = t.code.replace("{j}", &spec.id);
        let mut components = Vec::with_capacity(t.components.len());
        for c in &t.components {
            let role = pack.role(&c.account_role).ok_or_else(|| {
                PackError(format!(
                    "pack {}: undeclared role '{}'",
                    pack.pack_id, c.account_role
                ))
            })?;
            let account_number = account_map
                .get(&c.account_role)
                .cloned()
                .unwrap_or_else(|| role.suggested_number.clone());
            let input_account_number = match &c.input_account_role {
                None => None,
                Some(input) => {
                    let input_role = pack.role(input).ok_or_else(|| {
                        PackError(format!(
                            "pack {}: undeclared input role '{input}'",
                            pack.pack_id
                        ))
                    })?;
                    Some(
                        account_map
                            .get(input)
                            .cloned()
                            .unwrap_or_else(|| input_role.suggested_number.clone()),
                    )
                }
            };
            let offset_account_number = match &c.offset_account_role {
                None => None,
                Some(offset) => {
                    let offset_role = pack.role(offset).ok_or_else(|| {
                        PackError(format!(
                            "pack {}: undeclared offset role '{offset}'",
                            pack.pack_id
                        ))
                    })?;
                    Some(
                        account_map
                            .get(offset)
                            .cloned()
                            .unwrap_or_else(|| offset_role.suggested_number.clone()),
                    )
                }
            };
            components.push(TaxComponentSpec {
                name: c.name.clone(),
                rate: c.rate.clone(),
                account_number,
                input_account_number,
                offset_account_number,
                compound: c.compound,
            });
        }
        out.push(TaxCodeSpec {
            code,
            name: t.name.replace("{j}", &spec.id),
            jurisdiction: spec.id.clone(),
            inclusive: t.inclusive,
            components,
            effective_from: t.effective_from.clone(),
            effective_to: t.effective_to.clone(),
        });
    }
    // A withholding pack holds sections and never a tax code.
    if out.is_empty() && pack.pack_type == PackType::Tax {
        return Err(PackError(format!(
            "pack {}: no codes effective for jurisdiction '{jurisdiction}'{date}",
            pack.pack_id,
            date = document_date
                .map(|d| format!(" on {d}"))
                .unwrap_or_default()
        )));
    }
    Ok(out)
}

/// Parse a bundled descriptor — the packs directory is compile-time content,
/// so a malformed file is a build defect surfaced at startup/test.
pub fn parse_pack(raw: &str) -> Result<PackDescriptor, PackError> {
    let pack: PackDescriptor =
        serde_json::from_str(raw).map_err(|e| PackError(format!("descriptor json: {e}")))?;
    validate_pack(&pack)?;
    Ok(pack)
}

/// Load + validate every bundled descriptor. Called once by the registry.
pub fn builtin_packs() -> Vec<PackDescriptor> {
    const PACKS: &[(&str, &str)] = &[
        ("in-gst", include_str!("packs/in-gst.json")),
        ("eu-vat", include_str!("packs/eu-vat.json")),
        ("uk-vat", include_str!("packs/uk-vat.json")),
        ("gcc-vat", include_str!("packs/gcc-vat.json")),
        ("au-nz-gst", include_str!("packs/au-nz-gst.json")),
        ("us-sales-tax", include_str!("packs/us-sales-tax.json")),
    ];
    PACKS
        .iter()
        .map(|(name, raw)| {
            let pack = parse_pack(raw).unwrap_or_else(|e| panic!("bundled pack '{name}': {e}"));
            debug_assert_eq!(&pack.pack_id, name);
            pack
        })
        .collect()
}

/// Convert a materialized [`TaxCodeSpec`] into the persisted [`TaxCode`] row
/// shape carrying pack provenance.
pub fn into_code_with_provenance(
    spec: TaxCodeSpec,
    pack_id: &str,
    pack_version: &str,
    registration_id: Option<String>,
) -> TaxCode {
    let mut code = spec.into_code();
    code.pack_id = Some(pack_id.to_string());
    code.pack_version = Some(pack_version.to_string());
    code.registration_id = registration_id;
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The refusal says `wanted`; when it does not, the failure shows all it said.
    #[track_caller]
    fn assert_says(refusal: &str, wanted: &str) {
        let said = if refusal.contains(wanted) {
            wanted
        } else {
            refusal
        };
        assert_eq!(said, wanted);
    }

    /// `in-gst 2026.1.0`, the revision before rate selection and input
    /// accounts, as it shipped.
    fn previous_india() -> PackDescriptor {
        parse_pack(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/in-gst-2026.1.0.json"
        )))
        .unwrap()
    }

    /// `in-gst 2026.2.0`, the revision before reverse charge, input-credit
    /// rules and composition data, as it shipped.
    fn revision_2026_2() -> PackDescriptor {
        parse_pack(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/in-gst-2026.2.0.json"
        )))
        .unwrap()
    }

    /// `in-gst 2026.3.0`, the revision before return due dates and file
    /// formats, as it shipped.
    fn revision_2026_3() -> PackDescriptor {
        parse_pack(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/in-gst-2026.3.0.json"
        )))
        .unwrap()
    }

    #[test]
    fn every_bundled_pack_parses_and_validates() {
        let packs = builtin_packs();
        assert!(packs.len() >= 6);
        for p in &packs {
            assert!(!p.jurisdictions.is_empty(), "{}", p.pack_id);
        }
    }

    #[test]
    fn materialize_substitutes_jurisdiction_placeholder() {
        let packs = builtin_packs();
        let eu = packs.iter().find(|p| p.pack_id == "eu-vat").unwrap();
        let codes = materialize(eu, "DE", &HashMap::new(), None).unwrap();
        assert!(codes.iter().all(|c| c.jurisdiction == "DE"));
        assert!(codes.iter().any(|c| c.code == "VAT-DE-STD"));
        // The engine must accept every materialized code.
        for c in &codes {
            let code = c.clone().into_code();
            crate::tax::validate_tax_code(&code).unwrap();
        }
    }

    #[test]
    fn materialize_maps_roles_to_accounts() {
        let packs = builtin_packs();
        let pk = packs.iter().find(|p| p.pack_id == "in-gst").unwrap();
        let mut map = HashMap::new();
        map.insert("CGST_PAYABLE".to_string(), "2150".to_string());
        let codes = materialize(pk, "IN", &map, None).unwrap();
        let gst18 = codes.iter().find(|c| c.code == "GST18").unwrap();
        let cgst = gst18.components.iter().find(|c| c.name == "CGST").unwrap();
        assert_eq!(cgst.account_number, "2150");
        // Unmapped roles fall back to the pack's suggested number.
        let sgst = gst18.components.iter().find(|c| c.name == "SGST").unwrap();
        assert_eq!(sgst.account_number, "2120");
    }

    #[test]
    fn input_roles_are_validated_and_materialized_to_their_accounts() {
        let mut pk = previous_india();
        pk.account_roles.push(AccountRole {
            role: "CGST_INPUT".into(),
            suggested_number: "1410".into(),
            suggested_name: "CGST input credit".into(),
            account_type: "ASSET".into(),
        });
        fn cgst(p: &mut PackDescriptor) -> &mut ComponentTemplate {
            p.jurisdictions[0]
                .codes
                .iter_mut()
                .find(|t| t.code == "GST18")
                .unwrap()
                .components
                .iter_mut()
                .find(|c| c.name == "CGST")
                .unwrap()
        }
        cgst(&mut pk).input_account_role = Some("CGST_INPUT".into());
        validate_pack(&pk).unwrap();

        let codes = materialize(&pk, "IN", &HashMap::new(), None).unwrap();
        let gst18 = codes.iter().find(|c| c.code == "GST18").unwrap();
        let by_name = |n: &str| gst18.components.iter().find(|c| c.name == n).unwrap();
        assert_eq!(
            by_name("CGST").input_account_number.as_deref(),
            Some("1410")
        );
        assert_eq!(by_name("CGST").account_number, "2110");
        assert_eq!(by_name("SGST").input_account_number, None);
        let mapped = HashMap::from([("CGST_INPUT".to_string(), "1415".to_string())]);
        let codes = materialize(&pk, "IN", &mapped, None).unwrap();
        let gst18 = codes.iter().find(|c| c.code == "GST18").unwrap();
        let cgst_input = gst18.components.iter().find(|c| c.name == "CGST").unwrap();
        assert_eq!(cgst_input.input_account_number.as_deref(), Some("1415"));

        // Codes without an input role serialize exactly as before.
        let plain = materialize(&pk, "IN", &HashMap::new(), None).unwrap();
        let sgst =
            serde_json::to_value(&plain.iter().find(|c| c.code == "GST18").unwrap().components[1])
                .unwrap();
        assert!(sgst.get("input_account_number").is_none());

        cgst(&mut pk).input_account_role = Some("SGST_INPUT".into());
        let err = validate_pack(&pk).unwrap_err().0;
        assert_says(
            &err,
            "input role 'SGST_INPUT' must be a declared ASSET role",
        );
        // A declared LIABILITY role is not an input role either.
        cgst(&mut pk).input_account_role = Some("CGST_PAYABLE".into());
        let err = validate_pack(&pk).unwrap_err().0;
        assert_says(
            &err,
            "input role 'CGST_PAYABLE' must be a declared ASSET role",
        );
    }

    #[test]
    fn rate_selection_is_declared_by_item_category_rules_only() {
        let packs = builtin_packs();
        for p in &packs {
            assert_eq!(
                declares_rate_selection(p),
                p.pack_id == "in-gst",
                "{}",
                p.pack_id
            );
        }
        let bundled = packs.iter().find(|p| p.pack_id == "in-gst").unwrap();
        assert_eq!(bundled.version, "2026.4.0");
        assert!(declares_rate_selection(&revision_2026_2()));
        assert!(!declares_rate_selection(&previous_india()));

        let mut pk = previous_india();
        pk.jurisdictions[0].codes[0].applies_when = Some(AppliesWhen {
            not_item_category: Some(vec!["gst-0".into()]),
            ..AppliesWhen::default()
        });
        assert!(
            !declares_rate_selection(&pk),
            "a negative rule selects no rate"
        );
        pk.jurisdictions[0].codes[0].applies_when = Some(AppliesWhen {
            item_category: Some(vec!["gst-18".into()]),
            ..AppliesWhen::default()
        });
        assert!(declares_rate_selection(&pk));
    }

    /// The recoverable role each VAT or GST pack declares as its input role.
    const RECOVERABLE_ROLES: [(&str, &str, &str); 4] = [
        ("eu-vat", "VAT_RECOVERABLE", "VAT recoverable"),
        ("uk-vat", "VAT_RECOVERABLE", "VAT recoverable"),
        ("gcc-vat", "VAT_RECOVERABLE", "VAT recoverable"),
        ("au-nz-gst", "GST_RECOVERABLE", "GST recoverable"),
    ];

    /// `uk-vat 2026.1.0`, the revision before the recoverable role, as it
    /// shipped.
    fn previous_britain() -> PackDescriptor {
        parse_pack(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/uk-vat-2026.1.0.json"
        )))
        .unwrap()
    }

    #[test]
    fn the_other_bundled_packs_gain_a_recoverable_role_and_choose_no_rate() {
        let packs = builtin_packs();
        for p in &packs {
            let version = if p.pack_id == "in-gst" {
                "2026.4.0"
            } else {
                "2026.2.0"
            };
            assert_eq!(p.version, version, "{}", p.pack_id);
        }
        for (pack, role, name) in RECOVERABLE_ROLES {
            let p = packs.iter().find(|p| p.pack_id == pack).unwrap();
            let assets: Vec<&AccountRole> = p
                .account_roles
                .iter()
                .filter(|r| r.account_type == "ASSET")
                .collect();
            assert_eq!(assets.len(), 1, "{pack} declares one recoverable role");
            assert_eq!(
                (assets[0].role.as_str(), assets[0].suggested_number.as_str()),
                (role, "1400"),
                "{pack}"
            );
            assert_eq!(assets[0].suggested_name, name, "{pack}");
            let components: Vec<&ComponentTemplate> = p
                .jurisdictions
                .iter()
                .flat_map(|j| &j.codes)
                .flat_map(|t| &t.components)
                .collect();
            assert!(!components.is_empty(), "{pack}");
            for c in components {
                assert_eq!(c.input_account_role.as_deref(), Some(role), "{pack}");
                assert!(p
                    .role(&c.account_role)
                    .is_some_and(|r| r.account_type == "LIABILITY"));
            }
            assert!(!declares_rate_selection(p), "{pack} chooses no rate");
            // Materialized, each component posts purchases to 1400 and sales
            // to its payable account, in every jurisdiction.
            for j in &p.jurisdictions {
                for spec in materialize(p, &j.id, &HashMap::new(), None).unwrap() {
                    for c in &spec.components {
                        assert_eq!(c.input_account_number.as_deref(), Some("1400"));
                        assert_ne!(c.account_number, "1400");
                    }
                }
            }
            // The Update dialog shows these words before anything changes.
            let notes = p.notes.as_deref().unwrap();
            assert!(notes.starts_with("2026.2.0 posts the "), "{pack}: {notes}");
            assert!(notes.contains("1400"), "{pack}: {notes}");
        }
    }

    #[test]
    fn us_sales_tax_offers_its_codes_on_sales_only() {
        let packs = builtin_packs();
        let us = packs.iter().find(|p| p.pack_id == "us-sales-tax").unwrap();
        assert_eq!(us.version, "2026.2.0");
        assert!(us.account_roles.iter().all(|r| r.account_type != "ASSET"));
        let templates: Vec<&CodeTemplate> =
            us.jurisdictions.iter().flat_map(|j| &j.codes).collect();
        assert!(!templates.is_empty());
        for t in templates {
            let rule = t.applies_when.as_ref().expect("a rule");
            assert_eq!(rule.direction.as_deref(), Some("OUTPUT"), "{}", t.code);
            assert!(rule.supply.is_some(), "the supply rule stays: {}", t.code);
            assert!(t.components.iter().all(|c| c.input_account_role.is_none()));
        }
        assert!(!declares_rate_selection(us));
        assert!(us
            .notes
            .as_deref()
            .unwrap()
            .starts_with("2026.2.0 offers sales tax codes on sales only"));
    }

    #[test]
    fn the_previous_revisions_are_not_replaced_in_place() {
        let previous = previous_britain();
        assert_eq!(previous.version, "2026.1.0");
        assert_eq!(previous.account_roles.len(), 1);
        assert!(previous
            .jurisdictions
            .iter()
            .flat_map(|j| &j.codes)
            .flat_map(|t| &t.components)
            .all(|c| c.input_account_role.is_none()));
        // Everything the revision changes is the role, the input role on each
        // component and the notes: with those and the version put back, the
        // bundled pack is the previous one.
        let mut bundled = builtin_packs()
            .into_iter()
            .find(|p| p.pack_id == "uk-vat")
            .unwrap();
        bundled.version = previous.version.clone();
        bundled.notes = previous.notes.clone();
        bundled.account_roles.retain(|r| r.account_type != "ASSET");
        for c in bundled
            .jurisdictions
            .iter_mut()
            .flat_map(|j| &mut j.codes)
            .flat_map(|t| &mut t.components)
        {
            c.input_account_role = None;
        }
        assert_eq!(bundled, previous);
    }

    #[test]
    fn the_bundled_india_notes_name_both_changes_and_the_input_accounts() {
        let packs = builtin_packs();
        let india = packs.iter().find(|p| p.pack_id == "in-gst").unwrap();
        let notes = india.notes.as_deref().unwrap();
        // The registrations screen shows these words before an update
        // (requirement 6.5): the rate from the item's category, and input tax
        // on separate credit accounts.
        assert!(notes.contains("chooses the rate from each item's tax category"));
        assert!(notes.contains("posts input tax on new bills to separate credit accounts"));
        let inputs: Vec<(&str, &str, &str)> = india
            .account_roles
            .iter()
            .filter(|r| r.role.ends_with("_INPUT"))
            .map(|r| {
                (
                    r.role.as_str(),
                    r.suggested_number.as_str(),
                    r.account_type.as_str(),
                )
            })
            .collect();
        assert_eq!(
            inputs,
            [
                ("CGST_INPUT", "1410", "ASSET"),
                ("SGST_INPUT", "1420", "ASSET"),
                ("IGST_INPUT", "1430", "ASSET"),
            ]
        );
        // The previous revision is not replaced in place: it chose no rate.
        assert_eq!(previous_india().version, "2026.1.0");
        assert_ne!(previous_india().notes, india.notes);
    }

    #[test]
    fn materialize_filters_by_effective_window() {
        let packs = builtin_packs();
        let pk = packs.iter().find(|p| p.pack_id == "in-gst").unwrap();
        // GST 28% was abolished by GST 2.0 (2025-09-22); the 40% demerit slab
        // did not exist before it.
        let before = materialize(pk, "IN", &HashMap::new(), Some("2024-01-01")).unwrap();
        assert!(before.iter().any(|c| c.code == "GST28"));
        assert!(!before.iter().any(|c| c.code == "GST40"));
        let after = materialize(pk, "IN", &HashMap::new(), Some("2026-01-01")).unwrap();
        assert!(!after.iter().any(|c| c.code == "GST28"));
        assert!(after.iter().any(|c| c.code == "GST40"));
    }

    #[test]
    fn unknown_jurisdiction_and_bad_dates_error() {
        let packs = builtin_packs();
        let pk = packs.iter().find(|p| p.pack_id == "uk-vat").unwrap();
        assert!(materialize(pk, "XX", &HashMap::new(), None).is_err());
        let bad = r#"{"pack_id":"x","version":"1","display_name":"X",
            "registration_label":"ID","account_roles":[],
            "jurisdictions":[{"id":"XX","name":"x","codes":[
              {"code":"C","name":"c","effective_from":"not-a-date",
               "components":[{"name":"T","rate":"1","account_role":"R"}]}]}]}"#;
        assert!(parse_pack(bad).is_err());
        assert!(validate_date("effective_from", "2026-02-30").is_err());
        assert!(validate_date("effective_from", "2026-2-01").is_err());
        assert!(materialize(pk, "GB", &HashMap::new(), Some("2026-99-99")).is_err());
        let mut inverted = pk.clone();
        inverted.jurisdictions[0].codes[0].effective_from = Some("2026-12-01".into());
        inverted.jurisdictions[0].codes[0].effective_to = Some("2026-01-01".into());
        assert!(validate_pack(&inverted).is_err());
    }

    /// A small pack with one ordinary purchase code and one reverse-charge
    /// purchase code that offsets into the recoverable role.
    fn depth_pack() -> PackDescriptor {
        parse_pack(
            r#"{"pack_id":"xx-gst","version":"1","display_name":"X","registration_label":"ID",
            "account_roles":[
              {"role":"OUT","suggested_number":"2200","suggested_name":"Payable","account_type":"LIABILITY"},
              {"role":"RCM","suggested_number":"2210","suggested_name":"Payable on reverse charge","account_type":"LIABILITY"},
              {"role":"INP","suggested_number":"1400","suggested_name":"Recoverable","account_type":"ASSET"}],
            "jurisdictions":[{"id":"XX","name":"X","codes":[
              {"code":"STD","name":"Standard","applies_when":{"direction":"INPUT","reverse_charge":false,"home_scheme":["regular"]},
               "components":[{"name":"GST","rate":"18","account_role":"OUT","input_account_role":"INP"}]},
              {"code":"RC","name":"Reverse charge","applies_when":{"direction":"INPUT","reverse_charge":true},
               "components":[{"name":"GST","rate":"18","account_role":"RCM","offset_account_role":"INP"}]}]}]}"#,
        )
        .unwrap()
    }

    fn component_of<'a>(p: &'a mut PackDescriptor, code: &str) -> &'a mut ComponentTemplate {
        &mut p.jurisdictions[0]
            .codes
            .iter_mut()
            .find(|t| t.code == code)
            .unwrap()
            .components[0]
    }

    fn template_of<'a>(p: &'a mut PackDescriptor, code: &str) -> &'a mut CodeTemplate {
        p.jurisdictions[0]
            .codes
            .iter_mut()
            .find(|t| t.code == code)
            .unwrap()
    }

    #[test]
    fn a_reverse_charge_code_offsets_into_its_role_and_says_how_it_is_charged() {
        let pk = depth_pack();
        let codes = materialize(&pk, "XX", &HashMap::new(), None).unwrap();
        let by_code = |c: &str| codes.iter().find(|s| s.code == c).unwrap().clone();
        let rc = by_code("RC");
        assert_eq!(rc.components[0].account_number, "2210");
        assert_eq!(
            rc.components[0].offset_account_number.as_deref(),
            Some("1400")
        );
        assert_eq!(
            rc.clone().into_code().charge_basis(),
            crate::tax::types::ChargeBasis::ReverseCharge
        );
        let std = by_code("STD");
        assert_eq!(std.components[0].offset_account_number, None);
        assert_eq!(
            std.clone().into_code().charge_basis(),
            crate::tax::types::ChargeBasis::Supplier
        );
        // The account map moves the offset account like any other role.
        let mapped = HashMap::from([("INP".to_string(), "1455".to_string())]);
        let moved = materialize(&pk, "XX", &mapped, None).unwrap();
        let rc = moved.iter().find(|s| s.code == "RC").unwrap();
        assert_eq!(
            rc.components[0].offset_account_number.as_deref(),
            Some("1455")
        );
        // A code with no offset serializes exactly as it did before.
        let json = serde_json::to_value(&std.components[0]).unwrap();
        assert!(json.get("offset_account_number").is_none());
        assert_eq!(
            crate::tax::types::ChargeBasis::ReverseCharge.as_str(),
            "REVERSE_CHARGE"
        );
        assert_eq!(
            crate::tax::types::ChargeBasis::Supplier.as_str(),
            "SUPPLIER"
        );
    }

    #[test]
    fn each_offset_and_reverse_charge_rule_is_refused_with_its_reason() {
        validate_pack(&depth_pack()).unwrap();
        let refusal = |edit: &dyn Fn(&mut PackDescriptor)| {
            let mut p = depth_pack();
            edit(&mut p);
            validate_pack(&p).unwrap_err().0
        };
        // The offset role must be declared.
        let err = refusal(&|p| {
            component_of(p, "RC").offset_account_role = Some("NOPE".into());
        });
        assert_says(&err, "undeclared offset role 'NOPE'");
        // Only a reverse-charge code may name one.
        let err = refusal(&|p| {
            component_of(p, "STD").offset_account_role = Some("INP".into());
        });
        assert_says(&err, "not a reverse-charge code");
        let err = refusal(&|p| {
            template_of(p, "RC").applies_when = None;
        });
        assert_says(&err, "not a reverse-charge code");
        // A reverse-charge purchase code needs one on every component.
        let err = refusal(&|p| {
            component_of(p, "RC").offset_account_role = None;
        });
        assert_says(&err, "needs an offset role");
        // A reverse-charge code is never priced inclusive of tax.
        let err = refusal(&|p| {
            template_of(p, "RC").inclusive = true;
        });
        assert_says(&err, "cannot be priced inclusive of tax");
        // On sales a reverse-charge code needs no offset (nothing is assessed
        // on the seller), and may carry one.
        let mut sale = depth_pack();
        template_of(&mut sale, "RC").applies_when = Some(AppliesWhen {
            direction: Some("OUTPUT".into()),
            reverse_charge: Some(true),
            ..AppliesWhen::default()
        });
        component_of(&mut sale, "RC").offset_account_role = None;
        validate_pack(&sale).unwrap();
        // Ordinary inclusive codes stay valid.
        let mut inclusive = depth_pack();
        template_of(&mut inclusive, "STD").inclusive = true;
        validate_pack(&inclusive).unwrap();
    }

    #[test]
    fn home_scheme_names_only_known_schemes() {
        let refusal = |scheme: Vec<String>| {
            let mut p = depth_pack();
            template_of(&mut p, "STD")
                .applies_when
                .as_mut()
                .unwrap()
                .home_scheme = Some(scheme);
            validate_pack(&p).unwrap_err().0
        };
        for bad in [
            vec![],
            vec!["regular".into(), "turbo".into()],
            vec!["Regular".into()],
        ] {
            let err = refusal(bad);
            assert_says(&err, "home_scheme must list values of");
        }
        let mut ok = depth_pack();
        template_of(&mut ok, "STD")
            .applies_when
            .as_mut()
            .unwrap()
            .home_scheme = Some(vec!["regular".into(), "composition".into()]);
        validate_pack(&ok).unwrap();
    }

    fn rate(category: &str, rate: &str, from: Option<&str>, to: Option<&str>) -> CompositionRate {
        CompositionRate {
            category: category.into(),
            rate: rate.into(),
            effective_from: from.map(str::to_string),
            effective_to: to.map(str::to_string),
            source_ref: "CGST Rules 2017, rule 7".into(),
        }
    }

    #[test]
    fn an_ewaybill_threshold_is_an_amount_with_its_source() {
        let with = |amount: &str, source: &str| {
            let mut p = depth_pack();
            p.ewaybill_threshold = Some(EwaybillThreshold {
                amount: amount.into(),
                source_ref: source.into(),
            });
            validate_pack(&p)
        };
        with("1000.50", "test").unwrap();
        for (amount, source) in [("0", "test"), ("-1", "test"), ("x", "test"), ("1", " ")] {
            assert!(with(amount, source).is_err(), "{amount} {source:?}");
        }
        // No bundled pack states one until the owner has it reviewed.
        assert!(builtin_packs()
            .iter()
            .all(|p| p.ewaybill_threshold.is_none()));
    }

    #[test]
    fn composition_rates_name_a_category_a_rate_a_window_and_a_source() {
        let refusal = |rates: Vec<CompositionRate>| {
            let mut p = depth_pack();
            p.composition_rates = rates;
            validate_pack(&p).unwrap_err().0
        };
        let mut ok = depth_pack();
        ok.composition_rates = vec![
            rate("trader", "1", Some("2017-07-01"), Some("2024-03-31")),
            rate("trader", "0.5", Some("2024-04-01"), None),
            rate("services", "6", None, None),
        ];
        validate_pack(&ok).unwrap();
        let cases: Vec<(Vec<CompositionRate>, &str)> = vec![
            (
                vec![rate("wholesaler", "1", None, None)],
                "category is not one of",
            ),
            (vec![rate("trader", "one", None, None)], "is not a decimal"),
            (vec![rate("trader", "-1", None, None)], "rate out of domain"),
            (
                vec![rate("trader", "1", Some("2024-13-01"), None)],
                "is not YYYY-MM-DD",
            ),
            (
                vec![rate("trader", "1", Some("2025-01-01"), Some("2024-01-01"))],
                "inverted effective window",
            ),
            (
                vec![
                    rate("trader", "1", Some("2024-01-01"), Some("2024-12-31")),
                    rate("trader", "2", Some("2024-12-31"), None),
                ],
                "two rates overlap in time",
            ),
            (
                vec![
                    rate("trader", "1", None, None),
                    rate("trader", "2", None, None),
                ],
                "two rates overlap in time",
            ),
            (
                vec![{
                    let mut r = rate("trader", "1", None, None);
                    r.source_ref = " ".into();
                    r
                }],
                "source_ref",
            ),
        ];
        for (rates, why) in cases {
            let err = refusal(rates);
            assert_says(&err, why);
        }
    }

    #[test]
    fn the_bundled_india_depth_version_carries_its_data_and_marks_it_approximate() {
        let packs = builtin_packs();
        let india = packs.iter().find(|p| p.pack_id == "in-gst").unwrap();
        assert!(india.approximate);
        assert!(india
            .notes
            .as_deref()
            .unwrap()
            .contains("bundled defaults to check against current law"));
        // The three payable roles for reverse charge sit next to the input
        // roles of 2026.2.0.
        let role = |name: &str| india.role(name).unwrap();
        for (name, number) in [
            ("CGST_RCM_PAYABLE", "2115"),
            ("SGST_RCM_PAYABLE", "2125"),
            ("IGST_RCM_PAYABLE", "2135"),
        ] {
            assert_eq!(role(name).suggested_number, number);
            assert_eq!(role(name).account_type, "LIABILITY");
        }
        let templates = &india.jurisdictions[0].codes;
        let find = |code: &str| templates.iter().find(|t| t.code == code).unwrap();
        // Every supplier-charged code states that it is not reverse charge and
        // is the regular scheme's.
        let reverse_charge_codes = ["RCM5", "RCM18", "RCM-IGST5", "RCM-IGST18", "RCM-OUT"];
        for t in templates {
            let rule = t.applies_when.as_ref().unwrap();
            if t.code == "BOS0" {
                assert_eq!(rule.home_scheme, Some(vec!["composition".to_string()]));
                assert_eq!(rule.reverse_charge, Some(false));
                assert_eq!(rule.direction.as_deref(), Some("OUTPUT"));
            } else if reverse_charge_codes.contains(&t.code.as_str()) {
                assert_eq!(rule.reverse_charge, Some(true), "{}", t.code);
                assert_eq!(rule.home_scheme, None, "{}", t.code);
            } else {
                assert_eq!(rule.reverse_charge, Some(false), "{}", t.code);
                assert_eq!(
                    rule.home_scheme,
                    Some(vec!["regular".to_string()]),
                    "{}",
                    t.code
                );
            }
        }
        // The purchase codes offset each component into its input role and
        // are exclusive; the slab rates are the supplier slabs'.
        for (code, supply, category, rates) in [
            (
                "RCM5",
                "intra_state",
                "gst-5",
                vec![("CGST", "2.5"), ("SGST", "2.5")],
            ),
            (
                "RCM18",
                "intra_state",
                "gst-18",
                vec![("CGST", "9"), ("SGST", "9")],
            ),
            ("RCM-IGST5", "inter_state", "gst-5", vec![("IGST", "5")]),
            ("RCM-IGST18", "inter_state", "gst-18", vec![("IGST", "18")]),
        ] {
            let t = find(code);
            let rule = t.applies_when.as_ref().unwrap();
            assert_eq!(rule.direction.as_deref(), Some("INPUT"), "{code}");
            assert_eq!(rule.supply.as_deref(), Some(supply), "{code}");
            assert_eq!(
                rule.item_category,
                Some(vec![category.to_string()]),
                "{code}"
            );
            assert!(!t.inclusive, "{code}");
            let got: Vec<(&str, &str)> = t
                .components
                .iter()
                .map(|c| (c.name.as_str(), c.rate.as_str()))
                .collect();
            assert_eq!(got, rates, "{code}");
            for c in &t.components {
                let stem = c.name.as_str();
                assert_eq!(c.account_role, format!("{stem}_RCM_PAYABLE"), "{code}");
                assert_eq!(
                    c.offset_account_role,
                    Some(format!("{stem}_INPUT")),
                    "{code}"
                );
            }
        }
        for code in ["RCM-OUT", "BOS0"] {
            let t = find(code);
            assert_eq!(t.components.len(), 1, "{code}");
            assert_eq!(t.components[0].rate, "0", "{code}");
            assert_eq!(t.components[0].offset_account_role, None, "{code}");
            assert_eq!(
                t.applies_when.as_ref().unwrap().supply,
                None,
                "{code} offers itself on every supply so its refusal can be specific"
            );
        }
        // Every rule names where it comes from; the reverse-charge rules only
        // name slabs that have a reverse-charge purchase code.
        assert!(!india.rcm_rules.is_empty());
        assert!(!india.itc_rules.is_empty());
        for r in &india.rcm_rules {
            assert!(!r.source_ref.trim().is_empty(), "{}", r.key);
            let categories = r.item_category.as_ref().expect("a slab list");
            assert!(
                categories.iter().all(|c| c == "gst-5" || c == "gst-18"),
                "{}: {categories:?}",
                r.key
            );
        }
        for r in &india.itc_rules {
            assert!(!r.source_ref.trim().is_empty(), "{}", r.key);
            assert!(r.blocked, "{}", r.key);
        }
        let categories: Vec<&str> = india
            .composition_rates
            .iter()
            .map(|r| r.category.as_str())
            .collect();
        assert_eq!(
            categories,
            ["manufacturer", "trader", "restaurant", "services"]
        );
        assert!(india
            .composition_rates
            .iter()
            .all(|r| !r.source_ref.is_empty()));
        // The other bundled packs carry no depth data.
        for p in packs.iter().filter(|p| p.pack_id != "in-gst") {
            assert!(
                p.rcm_rules.is_empty() && p.itc_rules.is_empty(),
                "{}",
                p.pack_id
            );
            assert!(p.composition_rates.is_empty(), "{}", p.pack_id);
            assert!(p.declared_rcm_rules().is_none() && p.declared_itc_rules().is_none());
        }
        assert!(india.declared_rcm_rules().is_some() && india.declared_itc_rules().is_some());
    }

    #[test]
    fn the_previous_india_revision_is_not_replaced_in_place() {
        let previous = revision_2026_2();
        assert_eq!(previous.version, "2026.2.0");
        assert!(previous.rcm_rules.is_empty() && previous.itc_rules.is_empty());
        assert!(previous.composition_rates.is_empty() && !previous.approximate);
        // Everything 2026.3.0 changes is the version, the notes, the flag, the
        // three roles, the two keys on each supplier code, the six new codes
        // and the data: with those undone, that revision is the previous.
        let mut bundled = revision_2026_3();
        bundled.version = previous.version.clone();
        bundled.notes = previous.notes.clone();
        bundled.approximate = false;
        bundled
            .account_roles
            .retain(|r| !r.role.ends_with("_RCM_PAYABLE"));
        bundled.rcm_rules.clear();
        bundled.itc_rules.clear();
        bundled.composition_rates.clear();
        let codes = &mut bundled.jurisdictions[0].codes;
        codes.retain(|t| {
            ![
                "RCM5",
                "RCM18",
                "RCM-IGST5",
                "RCM-IGST18",
                "RCM-OUT",
                "BOS0",
            ]
            .contains(&t.code.as_str())
        });
        for t in codes {
            let rule = t.applies_when.as_mut().unwrap();
            rule.reverse_charge = None;
            rule.home_scheme = None;
        }
        assert_eq!(bundled, previous);
    }

    /// `2026.4.0` adds return data and nothing else: no code, role or rule of
    /// a registration changes when it is upgraded.
    #[test]
    fn the_return_revision_changes_no_code() {
        let previous = revision_2026_3();
        assert_eq!(previous.version, "2026.3.0");
        assert!(previous.return_due_rules.is_empty() && previous.return_files.is_empty());
        let mut bundled = builtin_packs()
            .into_iter()
            .find(|p| p.pack_id == "in-gst")
            .unwrap();
        assert_eq!(bundled.return_due_rules.len(), 4);
        for key in return_rules::FILE_KEYS {
            assert!(bundled.return_file(key).is_some(), "{key}");
        }
        bundled.version = previous.version.clone();
        bundled.notes = previous.notes.clone();
        bundled.return_due_rules.clear();
        bundled.return_files.clear();
        assert_eq!(bundled, previous);
        for p in builtin_packs().iter().filter(|p| p.pack_id != "in-gst") {
            assert!(p.return_due_rules.is_empty() && p.return_files.is_empty());
        }
    }

    use proptest::prelude::*;
    use std::collections::HashSet;

    // Property: for every bundled pack and jurisdiction, materializing any
    // in-range document date yields unique codes with no `{j}` placeholder,
    // all carrying rates the engine accepts.
    proptest! {
        #[test]
        fn materialized_codes_are_well_formed(
            year in 2020i32..2031,
            month in 1u32..13,
            day in 1u32..29,
            pack_idx in 0usize..6,
        ) {
            let packs = builtin_packs();
            let pack = &packs[pack_idx.min(packs.len() - 1)];
            let date = format!("{year}-{month:02}-{day:02}");
            for j in &pack.jurisdictions {
                match materialize(pack, &j.id, &HashMap::new(), Some(&date)) {
                    Ok(codes) => {
                        prop_assert!(!codes.is_empty());
                        let mut seen = HashSet::new();
                        for c in &codes {
                            prop_assert!(seen.insert(c.code.clone()), "duplicate {}", c.code);
                            let substituted = !c.code.contains("{j}");
                            prop_assert!(substituted, "unsubstituted code {}", c.code);
                            prop_assert_eq!(c.jurisdiction.as_str(), j.id.as_str());
                            for comp in &c.components {
                                prop_assert!(comp.rate.parse::<Decimal>().is_ok());
                            }
                            prop_assert!(crate::tax::validate_tax_code(&c.clone().into_code()).is_ok());
                        }
                    }
                    Err(e) => prop_assert!(e.0.contains("no codes effective")),
                }
            }
        }
    }
}
