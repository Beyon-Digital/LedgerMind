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

use crate::tax::types::{TaxCode, TaxCodeSpec, TaxComponentSpec};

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
}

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

fn is_category_slug(s: &str) -> bool {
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
    pub jurisdictions: Vec<JurisdictionSpec>,
}

impl PackDescriptor {
    /// The jurisdiction entry for `id`, e.g. `"DE"` or `"US-CA"`.
    pub fn jurisdiction(&self, id: &str) -> Option<&JurisdictionSpec> {
        self.jurisdictions.iter().find(|j| j.id == id)
    }

    fn role(&self, role: &str) -> Option<&AccountRole> {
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
            for c in &t.components {
                if !roles.contains(c.account_role.as_str()) {
                    return Err(PackError(format!(
                        "pack {}: code '{code}' references undeclared role '{}'",
                        pack.pack_id, c.account_role
                    )));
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
            components.push(TaxComponentSpec {
                name: c.name.clone(),
                rate: c.rate.clone(),
                account_number,
                input_account_number,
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
    if out.is_empty() {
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

    /// `in-gst 2026.1.0`, the revision before rate selection and input
    /// accounts, as it shipped.
    fn previous_india() -> PackDescriptor {
        parse_pack(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/in-gst-2026.1.0.json"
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
        assert!(
            err.contains("input role 'SGST_INPUT' must be a declared ASSET role"),
            "{err}"
        );
        // A declared LIABILITY role is not an input role either.
        cgst(&mut pk).input_account_role = Some("CGST_PAYABLE".into());
        let err = validate_pack(&pk).unwrap_err().0;
        assert!(
            err.contains("input role 'CGST_PAYABLE' must be a declared ASSET role"),
            "{err}"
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
        assert_eq!(bundled.version, "2026.2.0");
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
            assert_eq!(p.version, "2026.2.0", "{}", p.pack_id);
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
