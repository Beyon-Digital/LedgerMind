//! Allowlisted rule adapters. Bundled descriptors are templates awaiting
//! review; custom rules are structured data passed to the same calculator.

use std::collections::{HashMap, HashSet};

use serde::Serialize;

use crate::finance::commands::CommandError;
use crate::tax::store::PackCatalog;
use crate::tax::{materialize, validate_tax_code};

use super::types::{
    country, date, invalid, validate_period, EntityKind, SaveTaxProfile, TaxProfileSnapshot,
    CALCULATOR_VERSION, CUSTOM_PLUGIN_ID, CUSTOM_PLUGIN_VERSION, MAX_CUSTOM_CODES,
};

#[derive(Debug, Serialize)]
pub struct TaxEngineView {
    pub plugin_id: String,
    pub plugin_version: String,
    pub name: String,
    pub jurisdiction: String,
    pub tax_category: &'static str,
    pub readiness: &'static str,
    pub reason: &'static str,
    pub approximate: bool,
    pub code_count: usize,
    pub source_refs: Vec<String>,
    /// What the business's registration number is called here.
    pub registration_label: String,
}

#[derive(Debug, Serialize)]
pub struct TaxCatalog {
    pub country: String,
    pub entity_kind: EntityKind,
    pub as_of: String,
    pub entity_kinds: Vec<EntityKind>,
    pub engines: Vec<TaxEngineView>,
    pub filing_available: bool,
    pub income_tax_available: bool,
}

/// Source reference recorded for a runtime pack version.
fn descriptor_ref(id: &str, jurisdiction: &str, version: &str) -> String {
    format!(
        "extension-pack:{}@{version}",
        crate::tax::store::ext_pack_id(id, jurisdiction)
    )
}

/// The catalog served from the compiled-in packs (no database) — what a
/// fresh workspace is seeded with. Production reads use [`catalog_tx`].
pub fn catalog(
    country_code: &str,
    entity_kind: EntityKind,
    as_of: &str,
) -> Result<TaxCatalog, CommandError> {
    catalog_from(&PackCatalog::bundled(), country_code, entity_kind, as_of)
}

/// The catalog for an entity: its active runtime packs for the country.
pub async fn catalog_tx(
    tx: &sea_orm::DatabaseTransaction,
    entity_id: uuid::Uuid,
    country_code: &str,
    entity_kind: EntityKind,
    as_of: &str,
) -> Result<TaxCatalog, CommandError> {
    let packs = crate::tax::store::load_catalog_tx(tx, Some(entity_id)).await?;
    catalog_from(&packs, country_code, entity_kind, as_of)
}

pub fn catalog_from(
    packs: &PackCatalog,
    country_code: &str,
    entity_kind: EntityKind,
    as_of: &str,
) -> Result<TaxCatalog, CommandError> {
    let country = country(country_code)?;
    date("as_of", as_of)?;
    let mut engines = Vec::new();
    for pack in packs.descriptors() {
        for jurisdiction in &pack.jurisdictions {
            if jurisdiction.id != country && !jurisdiction.id.starts_with(&format!("{country}-")) {
                continue;
            }
            let code_count = jurisdiction
                .codes
                .iter()
                .filter(|c| crate::tax::pack::template_effective_on(c, as_of))
                .count();
            let (readiness, reason) = if entity_kind == EntityKind::Personal {
                (
                    "UNSUPPORTED",
                    "This plugin handles transaction taxes. Personal income-tax rules are not installed.",
                )
            } else if code_count == 0 {
                ("UNSUPPORTED", "No rule templates cover the selected date.")
            } else {
                (
                    "REVIEW_REQUIRED",
                    "Review the templates, eligibility and local rules before use. This plugin does not file returns or calculate income tax.",
                )
            };
            engines.push(TaxEngineView {
                plugin_id: pack.pack_id.clone(),
                plugin_version: pack.version.clone(),
                name: pack.display_name.clone(),
                jurisdiction: jurisdiction.id.clone(),
                tax_category: "TRANSACTION_TAX",
                readiness,
                reason,
                approximate: pack.approximate,
                code_count,
                source_refs: vec![descriptor_ref(
                    &pack.pack_id,
                    &jurisdiction.id,
                    &pack.version,
                )],
                registration_label: pack.registration_label.clone(),
            });
        }
    }
    engines.push(TaxEngineView {
        plugin_id: CUSTOM_PLUGIN_ID.into(),
        plugin_version: CUSTOM_PLUGIN_VERSION.into(),
        name: "Custom percentage rules".into(),
        jurisdiction: country.clone(),
        tax_category: "CUSTOM_PERCENTAGE",
        readiness: "CUSTOM_RULES_REQUIRED",
        reason: "Supply exact percentage components and source references for a draft calculation. This is not an income-tax or filing engine.",
        approximate: false,
        code_count: 0,
        source_refs: vec![],
        registration_label: String::new(),
    });
    engines.sort_by(|a, b| (&a.plugin_id, &a.jurisdiction).cmp(&(&b.plugin_id, &b.jurisdiction)));
    Ok(TaxCatalog {
        country,
        entity_kind,
        as_of: as_of.into(),
        entity_kinds: EntityKind::ALL.to_vec(),
        engines,
        filing_available: false,
        income_tax_available: false,
    })
}

/// Snapshot against the compiled-in packs (no database).
pub fn snapshot(spec: &SaveTaxProfile) -> Result<TaxProfileSnapshot, CommandError> {
    snapshot_from(&PackCatalog::bundled(), spec)
}

/// Snapshot against the entity's active runtime packs.
pub async fn snapshot_tx(
    tx: &sea_orm::DatabaseTransaction,
    entity_id: uuid::Uuid,
    spec: &SaveTaxProfile,
) -> Result<TaxProfileSnapshot, CommandError> {
    let packs = crate::tax::store::load_catalog_tx(tx, Some(entity_id)).await?;
    snapshot_from(&packs, spec)
}

pub fn snapshot_from(
    packs: &PackCatalog,
    spec: &SaveTaxProfile,
) -> Result<TaxProfileSnapshot, CommandError> {
    let country = country(&spec.country)?;
    validate_period(&spec.period_start, &spec.period_end)?;
    if !(0..i32::MAX).contains(&spec.expected_version) {
        return Err(invalid("expected_version", "out of range"));
    }
    let jurisdiction = spec
        .jurisdiction
        .as_deref()
        .unwrap_or(&country)
        .trim()
        .to_ascii_uppercase();
    if jurisdiction.len() > 16
        || (jurisdiction != country
            && (!jurisdiction.starts_with(&format!("{country}-")) || jurisdiction.len() < 4))
        || !jurisdiction
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(invalid(
            "jurisdiction",
            "must belong to the selected country",
        ));
    }
    if spec.source_refs.len() > 32
        || spec
            .source_refs
            .iter()
            .any(|r| r.trim().is_empty() || r.len() > 512)
    {
        return Err(invalid(
            "source_refs",
            "at most 32 nonempty references of 512 bytes",
        ));
    }
    let mut source_refs: Vec<_> = spec
        .source_refs
        .iter()
        .map(|r| r.trim().to_string())
        .collect();
    let mut codes = match (spec.plugin_id.as_deref(), spec.plugin_version.as_deref()) {
        (None, None) => {
            if !spec.custom_codes.is_empty() {
                return Err(invalid("custom_codes", "select the custom-rules plugin"));
            }
            Vec::new()
        }
        (Some(CUSTOM_PLUGIN_ID), Some(CUSTOM_PLUGIN_VERSION)) => {
            if spec.custom_codes.is_empty() || spec.custom_codes.len() > MAX_CUSTOM_CODES {
                return Err(invalid(
                    "custom_codes",
                    "supply between 1 and 64 rule definitions",
                ));
            }
            if source_refs.is_empty() {
                return Err(invalid(
                    "source_refs",
                    "custom rules require source references",
                ));
            }
            spec.custom_codes
                .iter()
                .cloned()
                .map(|c| c.into_code())
                .collect()
        }
        (Some(id), Some(version)) => {
            if !spec.custom_codes.is_empty() {
                return Err(invalid(
                    "custom_codes",
                    "bundled rules cannot be overridden",
                ));
            }
            if !packs.descriptors().iter().any(|d| d.pack_id == id) {
                return Err(CommandError::feature_unavailable("tax_plugin_unavailable"));
            }
            let pack = packs.descriptor(id, &jurisdiction).ok_or_else(|| {
                invalid(
                    "jurisdiction",
                    "the plugin has no rules for this jurisdiction",
                )
            })?;
            if version != pack.version {
                return Err(CommandError::version_conflict("tax_plugin", id));
            }
            if spec.entity_kind == EntityKind::Personal {
                return Err(CommandError::feature_unavailable(
                    "personal_income_tax_rules_not_installed",
                ));
            }
            let specs = materialize(pack, &jurisdiction, &HashMap::new(), None)
                .map_err(|e| invalid("jurisdiction", &e.to_string()))?;
            source_refs.push(descriptor_ref(id, &jurisdiction, version));
            specs
                .into_iter()
                .map(|code| crate::tax::pack::into_code_with_provenance(code, id, version, None))
                .collect()
        }
        _ => {
            return Err(invalid(
                "plugin_version",
                "plugin id and version must be provided together",
            ))
        }
    };
    let mut seen = HashSet::new();
    for code in &codes {
        validate_tax_code(code).map_err(|e| invalid("custom_codes", &e.to_string()))?;
        if let Some(from) = &code.effective_from {
            date("effective_from", from)?;
        }
        if let Some(to) = &code.effective_to {
            date("effective_to", to)?;
        }
        if code.jurisdiction != jurisdiction {
            return Err(invalid(
                "custom_codes",
                "rule jurisdiction differs from profile",
            ));
        }
        if code.components.len() > 32 || !seen.insert(code.code.clone()) {
            return Err(invalid(
                "custom_codes",
                "duplicate code or more than 32 components",
            ));
        }
    }
    // Capture every rule intersecting the period; previews still check the
    // exact document date. No rate is rewritten to fit a selected period.
    codes.retain(|c| {
        c.effective_from
            .as_deref()
            .is_none_or(|d| d <= spec.period_end.as_str())
            && c.effective_to
                .as_deref()
                .is_none_or(|d| d >= spec.period_start.as_str())
    });
    if spec.plugin_id.is_some() && codes.is_empty() {
        return Err(CommandError::feature_unavailable(
            "no_tax_rules_in_selected_period",
        ));
    }
    codes.sort_by(|a, b| a.code.cmp(&b.code));
    source_refs.sort();
    source_refs.dedup();
    Ok(TaxProfileSnapshot {
        country,
        entity_kind: spec.entity_kind,
        period_start: spec.period_start.clone(),
        period_end: spec.period_end.clone(),
        jurisdiction,
        plugin_id: spec.plugin_id.clone(),
        plugin_version: spec.plugin_version.clone(),
        calculator_version: CALCULATOR_VERSION.into(),
        status: "DRAFT".into(),
        readiness: if codes.is_empty() {
            "NEEDS_RULES"
        } else {
            "REVIEW_REQUIRED"
        }
        .into(),
        source_refs,
        codes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tax::profile::types::snapshot_digest;

    fn spec() -> SaveTaxProfile {
        SaveTaxProfile {
            country: "GB".into(),
            entity_kind: EntityKind::Company,
            period_start: "2026-01-01".into(),
            period_end: "2026-12-31".into(),
            jurisdiction: None,
            plugin_id: Some("uk-vat".into()),
            plugin_version: Some("2026.2.0".into()),
            expected_version: 0,
            source_refs: vec![],
            custom_codes: vec![],
            registration_number: None,
            account_map: Default::default(),
        }
    }

    #[test]
    fn personal_catalog_does_not_advertise_income_tax_or_automatic_filing() {
        let result = catalog("GB", EntityKind::Personal, "2026-10-18").unwrap();
        assert!(!result.filing_available);
        assert!(!result.income_tax_available);
        assert_eq!(
            result
                .engines
                .iter()
                .find(|e| e.plugin_id == "uk-vat")
                .unwrap()
                .readiness,
            "UNSUPPORTED"
        );
        let mut input = spec();
        input.entity_kind = EntityKind::Personal;
        assert_eq!(snapshot(&input).unwrap_err().code(), "FEATURE_UNAVAILABLE");
        input.plugin_id = None;
        input.plugin_version = None;
        assert_eq!(snapshot(&input).unwrap().readiness, "NEEDS_RULES");
    }

    #[test]
    fn snapshot_pins_version_jurisdiction_and_exact_rule_definitions() {
        let mut input = spec();
        let first = snapshot(&input).unwrap();
        assert!(!first.codes.is_empty());
        assert_eq!(first.status, "DRAFT");
        assert_eq!(first.codes[0].pack_version.as_deref(), Some("2026.2.0"));
        assert_eq!(
            snapshot_digest(&first).unwrap(),
            snapshot_digest(&snapshot(&input).unwrap()).unwrap()
        );
        input.plugin_version = Some("old-version".into());
        assert_eq!(snapshot(&input).unwrap_err().code(), "VERSION_CONFLICT");
        input = spec();
        input.jurisdiction = Some("FR".into());
        assert!(snapshot(&input).is_err());
    }

    #[test]
    fn custom_rules_require_source_and_reject_bundled_overrides() {
        let mut input = spec();
        input.custom_codes = vec![serde_json::from_value(serde_json::json!({
            "code":"EXAMPLE", "name":"Example rule", "jurisdiction":"GB", "inclusive":false,
            "components":[{"name":"Example", "rate":"7.125", "account_number":"2100"}]
        }))
        .unwrap()];
        assert!(snapshot(&input).is_err());
        input.plugin_id = Some(CUSTOM_PLUGIN_ID.into());
        input.plugin_version = Some(CUSTOM_PLUGIN_VERSION.into());
        assert!(snapshot(&input).is_err());
        input.source_refs.push("test-fixture:example-only".into());
        let result = snapshot(&input).unwrap();
        assert_eq!(result.codes[0].components[0].rate, "7.125");
        assert_eq!(result.readiness, "REVIEW_REQUIRED");
        input.custom_codes.push(input.custom_codes[0].clone());
        assert!(snapshot(&input).is_err());
    }
}
