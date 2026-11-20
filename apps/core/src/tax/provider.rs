//! Tax provider trait + registry — the Tier-B half of the plugin system.
//!
//! Every bundled pack is served by [`PackProvider`], whose `resolve` does
//! declarative `applies_when` matching over the classified supply. A
//! jurisdiction whose rules the descriptor language cannot express ships a
//! code provider instead (e.g. [`IndiaGstProvider`] picks CGST+SGST vs IGST
//! from the GSTIN-state × counterparty-state pairing). Providers never write
//! ledger tables — `resolve` returns code names for the caller to use with
//! the ordinary taxed-entry path.

use std::collections::HashMap;
use std::sync::Arc;

use crate::tax::pack::{builtin_packs, materialize, AppliesWhen, PackDescriptor};
use crate::tax::types::{TaxCodeSpec, TaxDirection};

/// The classified supply relationship between the workspace and the
/// counterparty — the input every `applies_when` rule and provider override
/// resolves against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Supply {
    /// Counterparty in the same jurisdiction, no finer resolution needed.
    Domestic,
    /// Same country, same region (e.g. same Indian state).
    IntraState,
    /// Same country, different region.
    InterState,
    /// Counterparty outside the home country (or the registration's
    /// jurisdiction's domestic market).
    Export,
    /// Not enough information to classify — providers should offer the
    /// union of domestic candidates rather than guessing.
    Unknown,
}

impl Supply {
    pub fn as_str(&self) -> &'static str {
        match self {
            Supply::Domestic => "domestic",
            Supply::IntraState => "intra_state",
            Supply::InterState => "inter_state",
            Supply::Export => "export",
            Supply::Unknown => "unknown",
        }
    }
}

/// Facts available at resolution time. `home_*` comes from
/// `workspace_preferences` (plus an optional explicit override);
/// `counterparty_*` describes the other side of the supply.
#[derive(Debug, Clone, Default)]
pub struct ResolveContext {
    /// Workspace country (ISO-2) — defaults from `workspace_preferences`.
    pub home_country: Option<String>,
    /// Workspace region/state code (`"MH"`, `"CA"`…).
    pub home_region: Option<String>,
    /// Counterparty country (ISO-2).
    pub counterparty_country: Option<String>,
    /// Counterparty region/state code.
    pub counterparty_region: Option<String>,
    /// OUTPUT (sales) or INPUT (purchases).
    pub direction: Option<TaxDirection>,
    /// `YYYY-MM-DD` the supply is dated — filters code templates by their
    /// `effective_from`/`effective_to` window.
    pub document_date: Option<String>,
    /// Item category slug (`food`, `books`…) — unknown means "do not narrow".
    pub item_category: Option<String>,
    /// Counterparty treatment (`registered`, `unregistered`, `composition`,
    /// `sez`, `overseas`) — unknown means "do not narrow".
    pub party_treatment: Option<String>,
    /// Whether reverse charge applies to this supply, when known.
    pub reverse_charge: Option<bool>,
}

/// The facts a determination rule is evaluated against, besides the
/// classified supply.
#[derive(Debug, Clone, Default)]
pub struct RuleFacts<'a> {
    pub direction: Option<&'a str>,
    pub item_category: Option<&'a str>,
    pub party_treatment: Option<&'a str>,
    pub reverse_charge: Option<bool>,
}

/// Whether a template's determination rule admits the situation. A rule key
/// constrains the result only when the caller supplied the corresponding
/// fact: an unknown fact never removes a template, a known fact that fails
/// the rule does — so adding a known fact can only shrink the result.
pub fn rule_applies(rule: Option<&AppliesWhen>, supply: Supply, facts: &RuleFacts<'_>) -> bool {
    let Some(a) = rule else {
        return true;
    };
    let supply_ok = match &a.supply {
        None => true,
        Some(want) if want == "domestic" => matches!(
            supply,
            Supply::Domestic | Supply::IntraState | Supply::Unknown
        ),
        Some(want) => {
            want == supply.as_str()
                || (supply == Supply::Unknown
                    && matches!(want.as_str(), "intra_state" | "inter_state"))
        }
    };
    let direction_ok = match (&a.direction, facts.direction) {
        (Some(w), Some(d)) if !d.is_empty() => w == d,
        _ => true,
    };
    let in_list = |list: &Option<Vec<String>>, fact: Option<&str>| match (list, fact) {
        (Some(list), Some(f)) => list.iter().any(|v| v == f),
        _ => true,
    };
    let category_ok = in_list(&a.item_category, facts.item_category)
        && match (&a.not_item_category, facts.item_category) {
            (Some(list), Some(f)) => !list.iter().any(|v| v == f),
            _ => true,
        };
    let party_ok = in_list(&a.party_treatment, facts.party_treatment);
    let reverse_ok = match (a.reverse_charge, facts.reverse_charge) {
        (Some(want), Some(have)) => want == have,
        _ => true,
    };
    supply_ok && direction_ok && category_ok && party_ok && reverse_ok
}

/// One suggested tax code from a provider's `resolve`.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ResolvedCode {
    /// The materialized `tax_codes.code` value.
    pub code: String,
    pub name: String,
    /// Registration jurisdiction the suggestion came from.
    pub jurisdiction: String,
    /// Supply classification that matched.
    pub supply: String,
    /// Human explanation — shown in pickers and copilot answers.
    pub reason: String,
    /// Whether a materialized active code exists for this suggestion — false
    /// means the pack is enabled but this code is inactive/not yet created.
    pub available: bool,
}

/// A tax-system provider — one per bundled pack.
///
/// `resolve` maps a [`ResolveContext`] onto the pack's code templates for the
/// registered jurisdiction. The default [`PackProvider`] implementation
/// classifies the supply generically and filters `applies_when` rules;
/// override it (or `classify`) for jurisdiction-specific branching.
pub trait TaxProvider: Send + Sync {
    /// The pack descriptor this provider serves.
    fn descriptor(&self) -> &PackDescriptor;

    /// Region implied by the tenant's own registration number, when the
    /// pack's identifier encodes one (a GSTIN's first two digits are the
    /// state code). Default: the identifier carries no region.
    fn home_region_from_registration(&self, _registration_number: &str) -> Option<String> {
        None
    }

    /// Classify the supply. The default is jurisdiction-agnostic: different
    /// country ⇒ export; same country + regions ⇒ intra/inter-state; no
    /// counterparty ⇒ domestic. When the registered jurisdiction carries a
    /// subdivision (`US-CA`), it supplies the default `home_region`.
    fn classify(&self, jurisdiction: &str, ctx: &ResolveContext) -> Supply {
        let home = ctx.home_country.as_deref().map(str::trim).unwrap_or("");
        let counter = ctx
            .counterparty_country
            .as_deref()
            .map(str::trim)
            .unwrap_or("");
        // Jurisdiction subdivisions (`US-CA`) imply the home region even
        // when the caller didn't pass one — a US-CA registration with a US-NY
        // customer is inter-state by construction.
        let home_region = ctx.home_region.clone().or_else(|| {
            jurisdiction
                .split_once('-')
                .map(|(_, sub)| sub.to_string())
                .filter(|s| !s.is_empty())
        });
        if !counter.is_empty() && !home.is_empty() && counter != home {
            return Supply::Export;
        }
        // Foreign counterparty when no home country is on file: anything that
        // is not the registration's own jurisdiction is an export.
        if !counter.is_empty() && home.is_empty() {
            let domestic =
                counter == jurisdiction || (jurisdiction.starts_with(&format!("{counter}-")));
            return if domestic {
                Supply::Domestic
            } else {
                Supply::Export
            };
        }
        match (home_region.as_deref(), ctx.counterparty_region.as_deref()) {
            (Some(h), Some(c)) if !h.is_empty() && !c.is_empty() => {
                if h == c {
                    Supply::IntraState
                } else {
                    Supply::InterState
                }
            }
            _ => Supply::Domestic,
        }
    }

    /// A reason token when the supply described by `ctx` is outside the
    /// document tax of `jurisdiction` altogether (the tax is settled some
    /// other way), so no code of this pack applies. Default: every supply is
    /// inside the tax.
    fn outside_scope(&self, _jurisdiction: &str, _ctx: &ResolveContext) -> Option<&'static str> {
        None
    }

    /// Suggest code templates for `jurisdiction` under `ctx`.
    fn resolve(&self, jurisdiction: &str, ctx: &ResolveContext) -> Vec<ResolvedCode> {
        let Some(spec) = self.descriptor().jurisdiction(jurisdiction) else {
            return Vec::new();
        };
        let supply = self.classify(jurisdiction, ctx);
        let direction = ctx.direction.map(|d| d.as_str());
        let facts = RuleFacts {
            direction,
            item_category: ctx.item_category.as_deref(),
            party_treatment: ctx.party_treatment.as_deref(),
            reverse_charge: ctx.reverse_charge,
        };
        let mut out = Vec::new();
        // Undated resolution defaults to today — matching the posting-time
        // window enforcement in `expand_taxed_entry`.
        let doc_date = ctx
            .document_date
            .clone()
            .unwrap_or_else(|| chrono::Utc::now().format("%Y-%m-%d").to_string());
        for t in &spec.codes {
            let code = t.code.replace("{j}", &spec.id);
            if !crate::tax::pack::template_effective_on(t, &doc_date) {
                continue;
            }
            let applies = rule_applies(t.applies_when.as_ref(), supply, &facts);
            if !applies {
                continue;
            }
            out.push(ResolvedCode {
                name: t.name.replace("{j}", &spec.id),
                code,
                jurisdiction: spec.id.clone(),
                supply: supply.as_str().to_string(),
                reason: format!(
                    "{} supply in {}",
                    supply.as_str().replace('_', " "),
                    spec.id
                ),
                available: true,
            });
        }
        out
    }
}

/// The default provider — data-only `applies_when` matching.
pub struct PackProvider {
    descriptor: PackDescriptor,
}

impl PackProvider {
    pub fn new(descriptor: PackDescriptor) -> Self {
        Self { descriptor }
    }
}

impl TaxProvider for PackProvider {
    fn descriptor(&self) -> &PackDescriptor {
        &self.descriptor
    }
}

/// India GST — place-of-supply switching between the CGST+SGST split
/// (intra-state) and IGST (inter-state / export). The generic classifier is
/// right except that an unknown counterparty state should surface BOTH the
/// intra and inter sets rather than collapsing to domestic-only codes.
pub struct IndiaGstProvider {
    descriptor: PackDescriptor,
}

impl IndiaGstProvider {
    pub fn new(descriptor: PackDescriptor) -> Self {
        Self { descriptor }
    }
}

impl TaxProvider for IndiaGstProvider {
    fn descriptor(&self) -> &PackDescriptor {
        &self.descriptor
    }

    fn classify(&self, jurisdiction: &str, ctx: &ResolveContext) -> Supply {
        let counter = ctx
            .counterparty_country
            .as_deref()
            .map(str::trim)
            .unwrap_or("");
        // A sale to a unit in a special economic zone is zero-rated under
        // LUT like an export, whatever state the unit is in. Purchases from
        // such a unit are not classified here (see `outside_scope`).
        if ctx.direction == Some(TaxDirection::Output)
            && ctx.party_treatment.as_deref() == Some("sez")
        {
            return Supply::Export;
        }
        // GST is India-only: a known foreign counterparty is an export under
        // LUT regardless of the home state.
        if !counter.is_empty() && counter != jurisdiction {
            return Supply::Export;
        }
        match (&ctx.home_region, &ctx.counterparty_region) {
            (Some(h), Some(c)) if !h.is_empty() && !c.is_empty() => {
                if h == c {
                    Supply::IntraState
                } else {
                    Supply::InterState
                }
            }
            // Counterparty region unknown: an Indian customer defaults to
            // intra-state only when it is explicitly confirmed; otherwise
            // the honest answer is "unknown" so resolve returns both sets.
            _ if counter == jurisdiction => Supply::Unknown,
            _ => Supply::Unknown,
        }
    }

    /// Purchases only. A supplier that is unregistered or under the
    /// composition scheme does not charge GST (`supplier_not_charging_gst`).
    /// Goods and services from abroad, and supplies from a special economic
    /// zone unit, carry IGST that is paid on the bill of entry or under
    /// reverse charge, not on the supplier's document
    /// (`import_outside_document_tax`).
    fn outside_scope(&self, jurisdiction: &str, ctx: &ResolveContext) -> Option<&'static str> {
        if ctx.direction != Some(TaxDirection::Input) {
            return None;
        }
        let treatment = ctx.party_treatment.as_deref();
        if matches!(treatment, Some("unregistered" | "composition")) {
            return Some("supplier_not_charging_gst");
        }
        let foreign = ctx
            .counterparty_country
            .as_deref()
            .map(str::trim)
            .is_some_and(|c| !c.is_empty() && c != jurisdiction);
        if foreign || matches!(treatment, Some("sez" | "overseas")) {
            return Some("import_outside_document_tax");
        }
        None
    }

    fn home_region_from_registration(&self, registration_number: &str) -> Option<String> {
        gstin_state(registration_number).map(str::to_string)
    }
}

/// GST state codes 01–38 in order, mapped to ISO 3166-2:IN region codes
/// (28 was pre-bifurcation Andhra Pradesh, now TG's neighbor AP at 37;
/// 99 = Other Territory maps to none). Used to recover the registered
/// home state from a GSTIN's leading two digits.
const GSTIN_STATES: &[&str] = &[
    "JK", "HP", "PB", "CH", "UT", "HR", "DL", "RJ", "UP", "BR", // 01-10
    "SK", "AR", "NL", "MN", "MZ", "TR", "ML", "AS", "WB", "JH", // 11-20
    "OR", "CT", "MP", "GJ", "DD", "DH", "MH", "AP", "KA", "GA", // 21-30
    "LD", "KL", "TN", "PY", "AN", "TG", "AP", "LA", // 31-38
];

fn gstin_state(gstin: &str) -> Option<&'static str> {
    let code: usize = gstin.trim().get(..2)?.parse().ok()?;
    GSTIN_STATES.get(code.checked_sub(1)?).copied()
}

/// The provider that serves a descriptor: a coded provider where the pack
/// names one the binary has (India GST), else the data-driven default.
pub fn provider_for(pack: PackDescriptor) -> Arc<dyn TaxProvider> {
    match pack.provider.as_deref() {
        Some("in-gst") => Arc::new(IndiaGstProvider::new(pack)),
        _ => Arc::new(PackProvider::new(pack)),
    }
}

/// Build the provider registry: every bundled pack gets a provider — a code
/// provider where the descriptor names one, else the default [`PackProvider`].
fn build_registry() -> HashMap<String, Arc<dyn TaxProvider>> {
    let mut out: HashMap<String, Arc<dyn TaxProvider>> = HashMap::new();
    for pack in builtin_packs() {
        let pack_id = pack.pack_id.clone();
        out.insert(pack_id, provider_for(pack));
    }
    out
}

fn registry() -> &'static HashMap<String, Arc<dyn TaxProvider>> {
    static REGISTRY: std::sync::OnceLock<HashMap<String, Arc<dyn TaxProvider>>> =
        std::sync::OnceLock::new();
    REGISTRY.get_or_init(build_registry)
}

/// All registered providers, descriptor order (sorted by pack_id).
pub fn providers() -> Vec<Arc<dyn TaxProvider>> {
    let mut v: Vec<_> = registry().values().cloned().collect();
    v.sort_by(|a, b| a.descriptor().pack_id.cmp(&b.descriptor().pack_id));
    v
}

/// The provider serving `pack_id`.
pub fn provider(pack_id: &str) -> Option<Arc<dyn TaxProvider>> {
    registry().get(pack_id).cloned()
}

/// Every jurisdiction entry across all packs, for catalog listings.
pub fn jurisdictions() -> Vec<(String, String, String, String, usize)> {
    let mut out = Vec::new();
    for p in providers() {
        let d = p.descriptor();
        for j in &d.jurisdictions {
            out.push((
                d.pack_id.clone(),
                j.id.clone(),
                j.name.clone(),
                d.display_name.clone(),
                j.codes.len(),
            ));
        }
    }
    out
}

/// Materialize the codes a registration would create — resolution preview for
/// the enable endpoint and the upgrade path.
pub fn preview_codes(
    pack: &PackDescriptor,
    jurisdiction: &str,
    account_map: &HashMap<String, String>,
    document_date: Option<&str>,
) -> Result<Vec<TaxCodeSpec>, crate::tax::pack::PackError> {
    materialize(pack, jurisdiction, account_map, document_date)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(
        home_region: Option<&str>,
        counter_country: Option<&str>,
        counter_region: Option<&str>,
    ) -> ResolveContext {
        ResolveContext {
            home_country: Some("IN".to_string()),
            home_region: home_region.map(str::to_string),
            counterparty_country: counter_country.map(str::to_string),
            counterparty_region: counter_region.map(str::to_string),
            ..Default::default()
        }
    }

    fn gst() -> Arc<dyn TaxProvider> {
        provider("in-gst").unwrap()
    }

    #[test]
    fn registry_loads_all_bundled_packs() {
        let list = providers();
        assert!(list.len() >= 6);
        for p in &list {
            assert!(!p.descriptor().jurisdictions.is_empty());
        }
    }

    #[test]
    fn india_same_state_resolves_intra_state_split() {
        let out = gst().resolve("IN", &ctx(Some("GJ"), Some("IN"), Some("GJ")));
        assert!(!out.is_empty());
        assert!(out.iter().all(|r| r.supply == "intra_state"));
        assert!(out.iter().any(|r| r.code == "GST18"));
        assert!(!out.iter().any(|r| r.code.starts_with("IGST")));
    }

    #[test]
    fn india_other_state_resolves_igst() {
        let out = gst().resolve("IN", &ctx(Some("GJ"), Some("IN"), Some("MH")));
        assert!(out.iter().all(|r| r.supply == "inter_state"));
        assert!(out.iter().any(|r| r.code == "IGST18"));
        assert!(!out.iter().any(|r| r.code.starts_with("GST")));
    }

    #[test]
    fn india_foreign_counterparty_resolves_export() {
        let out = gst().resolve("IN", &ctx(Some("GJ"), Some("DE"), None));
        assert_eq!(
            out.iter().map(|r| r.code.as_str()).collect::<Vec<_>>(),
            ["EXP0"]
        );
        assert!(out.iter().all(|r| r.supply == "export"));
    }

    #[test]
    fn india_unknown_region_offers_both_sets() {
        // Tier-B value: rather than guessing intra vs inter, the provider
        // surfaces both so the user (or copilot) picks explicitly.
        let out = gst().resolve("IN", &ctx(Some("GJ"), Some("IN"), None));
        assert!(out.iter().all(|r| r.supply == "unknown"));
        assert!(out.iter().any(|r| r.code == "GST18"));
        assert!(out.iter().any(|r| r.code == "IGST18"));
        assert!(!out.iter().any(|r| r.code == "EXP0"));
    }

    #[test]
    fn uk_domestic_excludes_export_code() {
        let uk = provider("uk-vat").unwrap();
        let ctx = ResolveContext {
            home_country: Some("GB".into()),
            counterparty_country: Some("GB".into()),
            ..Default::default()
        };
        let out = uk.resolve("GB", &ctx);
        assert!(out.iter().any(|r| r.code == "VAT-GB-STD"));
        assert!(!out.iter().any(|r| r.code == "VAT-GB-EXP"));
        let foreign = ResolveContext {
            home_country: Some("GB".into()),
            counterparty_country: Some("FR".into()),
            ..Default::default()
        };
        let out = uk.resolve("GB", &foreign);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].code, "VAT-GB-EXP");
    }

    #[test]
    fn eu_reverse_charge_code_matches_export() {
        let eu = provider("eu-vat").unwrap();
        let ctx = ResolveContext {
            home_country: Some("DE".into()),
            counterparty_country: Some("FR".into()),
            ..Default::default()
        };
        let out = eu.resolve("DE", &ctx);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].code, "VAT-DE-RC");
    }

    #[test]
    fn destination_registration_classifies_domestic() {
        // Multi-registration: a DE workspace's FR registration is domestic
        // for French supplies — its home country is FR, not the workspace's.
        let eu = provider("eu-vat").unwrap();
        let ctx = ResolveContext {
            home_country: Some("FR".into()),
            counterparty_country: Some("FR".into()),
            ..Default::default()
        };
        let out = eu.resolve("FR", &ctx);
        assert!(out.iter().all(|r| r.supply == "domestic"));
        assert!(out.iter().any(|r| r.code == "VAT-FR-STD"));
        assert!(!out.iter().any(|r| r.code == "VAT-FR-RC"));
    }

    #[test]
    fn gstin_leading_digits_derive_the_registered_state() {
        let gst = gst();
        assert_eq!(
            gst.home_region_from_registration("24AALCA0932N1Z5"),
            Some("GJ".to_string())
        );
        assert_eq!(
            gst.home_region_from_registration(" 27AAAPL1234C1ZV"),
            Some("MH".to_string())
        );
        assert_eq!(
            gst.home_region_from_registration("36XYZ"),
            Some("TG".to_string())
        );
        assert_eq!(gst.home_region_from_registration("99OTHER"), None);
        assert_eq!(gst.home_region_from_registration(""), None);
        assert_eq!(gst.home_region_from_registration("GJ"), None);
        // Other packs' identifiers carry no region.
        let eu = provider("eu-vat").unwrap();
        assert_eq!(eu.home_region_from_registration("DE123456789"), None);
    }

    #[test]
    fn undated_resolve_uses_today_for_the_window() {
        // GST28/IGST28 expired 2025-09-21 — an undated resolve must not
        // suggest codes that posting would reject today.
        let out = gst().resolve("IN", &ctx(Some("GJ"), Some("IN"), Some("GJ")));
        assert!(!out.iter().any(|r| r.code == "GST28"));
        assert!(out.iter().any(|r| r.code == "GST18"));
        // An explicitly backdated document still sees the old code.
        let mut dated = ctx(Some("GJ"), Some("IN"), Some("GJ"));
        dated.document_date = Some("2024-06-01".to_string());
        let out = gst().resolve("IN", &dated);
        assert!(out.iter().any(|r| r.code == "GST28"));
    }

    fn rule(f: impl FnOnce(&mut AppliesWhen)) -> AppliesWhen {
        let mut a = AppliesWhen::default();
        f(&mut a);
        a
    }

    #[test]
    fn determination_rules_use_known_facts_and_ignore_unknown_ones() {
        let food_only = rule(|a| a.item_category = Some(vec!["food".into()]));
        let not_food = rule(|a| a.not_item_category = Some(vec!["food".into()]));
        let unknown = RuleFacts::default();
        let food = RuleFacts {
            item_category: Some("food"),
            ..Default::default()
        };
        let books = RuleFacts {
            item_category: Some("books"),
            ..Default::default()
        };
        // Unknown fact never removes a template.
        assert!(rule_applies(Some(&food_only), Supply::Domestic, &unknown));
        assert!(rule_applies(Some(&not_food), Supply::Domestic, &unknown));
        // Known facts narrow.
        assert!(rule_applies(Some(&food_only), Supply::Domestic, &food));
        assert!(!rule_applies(Some(&food_only), Supply::Domestic, &books));
        assert!(!rule_applies(Some(&not_food), Supply::Domestic, &food));
        assert!(rule_applies(Some(&not_food), Supply::Domestic, &books));

        let sez = rule(|a| a.party_treatment = Some(vec!["sez".into(), "overseas".into()]));
        let registered = RuleFacts {
            party_treatment: Some("registered"),
            ..Default::default()
        };
        assert!(rule_applies(Some(&sez), Supply::Domestic, &unknown));
        assert!(!rule_applies(Some(&sez), Supply::Domestic, &registered));

        let rc = rule(|a| a.reverse_charge = Some(true));
        let ordinary = rule(|a| a.reverse_charge = Some(false));
        let rc_yes = RuleFacts {
            reverse_charge: Some(true),
            ..Default::default()
        };
        let rc_no = RuleFacts {
            reverse_charge: Some(false),
            ..Default::default()
        };
        assert!(rule_applies(Some(&rc), Supply::Domestic, &unknown));
        assert!(rule_applies(Some(&ordinary), Supply::Domestic, &unknown));
        assert!(rule_applies(Some(&rc), Supply::Domestic, &rc_yes));
        assert!(!rule_applies(Some(&rc), Supply::Domestic, &rc_no));
        assert!(!rule_applies(Some(&ordinary), Supply::Domestic, &rc_yes));
        assert!(rule_applies(None, Supply::Export, &rc_yes));
    }

    #[test]
    fn data_driven_resolution_narrows_by_item_category() {
        let pack = crate::tax::pack::parse_pack(
            r#"{"pack_id":"xx-vat","version":"1","display_name":"X","registration_label":"ID",
            "account_roles":[{"role":"OUT","suggested_number":"2200","suggested_name":"VAT","account_type":"LIABILITY"}],
            "jurisdictions":[{"id":"XX","name":"X","codes":[
              {"code":"STD","name":"Standard","applies_when":{"not_item_category":["food"]},
               "components":[{"name":"VAT","rate":"20","account_role":"OUT"}]},
              {"code":"RED","name":"Reduced","applies_when":{"item_category":["food"]},
               "components":[{"name":"VAT","rate":"5","account_role":"OUT"}]},
              {"code":"ZERO","name":"Zero","applies_when":{"supply":"export"},
               "components":[{"name":"VAT","rate":"0","account_role":"OUT"}]}]}]}"#,
        )
        .unwrap();
        let p = provider_for(pack);
        let codes = |ctx: &ResolveContext| -> Vec<String> {
            p.resolve("XX", ctx).into_iter().map(|r| r.code).collect()
        };
        let mut ctx = ResolveContext {
            home_country: Some("XX".into()),
            counterparty_country: Some("XX".into()),
            ..Default::default()
        };
        assert_eq!(codes(&ctx), ["STD", "RED"], "unknown category offers both");
        ctx.item_category = Some("food".into());
        assert_eq!(codes(&ctx), ["RED"]);
        ctx.item_category = Some("books".into());
        assert_eq!(codes(&ctx), ["STD"]);
    }

    fn party_ctx(
        direction: TaxDirection,
        treatment: Option<&str>,
        country: Option<&str>,
        regions: (Option<&str>, Option<&str>),
    ) -> ResolveContext {
        ResolveContext {
            direction: Some(direction),
            party_treatment: treatment.map(str::to_string),
            ..ctx(regions.0, country, regions.1)
        }
    }

    #[test]
    fn india_sale_to_an_sez_unit_is_an_export_in_any_state() {
        let gst = gst();
        for region in [Some("GJ"), Some("MH"), None] {
            let c = party_ctx(
                TaxDirection::Output,
                Some("sez"),
                Some("IN"),
                (Some("GJ"), region),
            );
            assert_eq!(gst.classify("IN", &c), Supply::Export);
            let out = gst.resolve("IN", &c);
            assert_eq!(
                out.iter().map(|r| r.code.as_str()).collect::<Vec<_>>(),
                ["EXP0"]
            );
        }
        // Without the treatment, or on a purchase, the state decides as before.
        let registered = party_ctx(
            TaxDirection::Output,
            Some("registered"),
            Some("IN"),
            (Some("GJ"), Some("GJ")),
        );
        assert_eq!(gst.classify("IN", &registered), Supply::IntraState);
        let purchase = party_ctx(
            TaxDirection::Input,
            Some("sez"),
            Some("IN"),
            (Some("GJ"), Some("GJ")),
        );
        assert_eq!(gst.classify("IN", &purchase), Supply::IntraState);
        let undirected = ResolveContext {
            party_treatment: Some("sez".into()),
            ..ctx(Some("GJ"), Some("IN"), Some("GJ"))
        };
        assert_eq!(gst.classify("IN", &undirected), Supply::IntraState);
    }

    #[test]
    fn india_purchases_outside_the_document_tax_say_why() {
        let gst = gst();
        let reason = |direction, treatment, country| {
            gst.outside_scope(
                "IN",
                &party_ctx(direction, treatment, country, (Some("GJ"), Some("GJ"))),
            )
        };
        let input = TaxDirection::Input;
        assert_eq!(
            reason(input, Some("unregistered"), Some("IN")),
            Some("supplier_not_charging_gst")
        );
        assert_eq!(
            reason(input, Some("composition"), None),
            Some("supplier_not_charging_gst")
        );
        // The treatment is the more specific fact when both apply.
        assert_eq!(
            reason(input, Some("unregistered"), Some("US")),
            Some("supplier_not_charging_gst")
        );
        for (treatment, country) in [
            (Some("sez"), Some("IN")),
            (Some("overseas"), None),
            (Some("registered"), Some("US")),
            (None, Some("DE")),
        ] {
            assert_eq!(
                reason(input, treatment, country),
                Some("import_outside_document_tax"),
                "{treatment:?} {country:?}"
            );
        }
        for (treatment, country) in [
            (Some("registered"), Some("IN")),
            (None, Some("IN")),
            (None, None),
            (Some("registered"), Some(" ")),
        ] {
            assert_eq!(reason(input, treatment, country), None);
        }
        // Sales are never outside the tax, and neither are undirected supplies.
        for treatment in ["unregistered", "composition", "sez", "overseas"] {
            assert_eq!(
                reason(TaxDirection::Output, Some(treatment), Some("US")),
                None
            );
        }
        let undirected = ResolveContext {
            party_treatment: Some("unregistered".into()),
            ..Default::default()
        };
        assert_eq!(gst.outside_scope("IN", &undirected), None);
        // Other packs state no such scope.
        let uk = provider("uk-vat").unwrap();
        let ctx = party_ctx(input, Some("unregistered"), Some("FR"), (None, None));
        assert_eq!(uk.outside_scope("GB", &ctx), None);
    }

    use proptest::prelude::*;

    fn arb_rule() -> impl Strategy<Value = AppliesWhen> {
        let cats = prop::option::of(prop::collection::vec(
            prop::sample::select(vec!["food", "books", "fuel"]),
            1..3,
        ));
        (
            prop::option::of(prop::sample::select(vec![
                "domestic",
                "intra_state",
                "inter_state",
                "export",
            ])),
            prop::option::of(prop::sample::select(vec!["OUTPUT", "INPUT"])),
            cats.clone(),
            cats,
            prop::option::of(prop::collection::vec(
                prop::sample::select(vec!["registered", "unregistered", "sez"]),
                1..3,
            )),
            prop::option::of(any::<bool>()),
        )
            .prop_map(|(s, d, ic, nic, pt, rc)| AppliesWhen {
                supply: s.map(str::to_string),
                direction: d.map(str::to_string),
                item_category: ic.map(|v| v.into_iter().map(str::to_string).collect()),
                not_item_category: nic.map(|v| v.into_iter().map(str::to_string).collect()),
                party_treatment: pt.map(|v| v.into_iter().map(str::to_string).collect()),
                reverse_charge: rc,
            })
    }

    proptest! {
        // P6: learning a fact can only narrow the result — if a rule admits
        // the situation once more facts are known, it admitted it before.
        #[test]
        fn p6_known_facts_only_narrow(
            rule in arb_rule(),
            supply in prop::sample::select(vec![
                Supply::Domestic, Supply::IntraState, Supply::InterState, Supply::Export, Supply::Unknown,
            ]),
            dir in prop::option::of(prop::sample::select(vec!["OUTPUT", "INPUT"])),
            cat in prop::option::of(prop::sample::select(vec!["food", "books", "fuel"])),
            party in prop::option::of(prop::sample::select(vec!["registered", "unregistered", "sez"])),
            rc in prop::option::of(any::<bool>()),
            mask in 0u8..16,
        ) {
            let full = RuleFacts { direction: dir, item_category: cat, party_treatment: party, reverse_charge: rc };
            // `less` forgets the facts selected by the mask.
            let less = RuleFacts {
                direction: if mask & 1 == 0 { full.direction } else { None },
                item_category: if mask & 2 == 0 { full.item_category } else { None },
                party_treatment: if mask & 4 == 0 { full.party_treatment } else { None },
                reverse_charge: if mask & 8 == 0 { full.reverse_charge } else { None },
            };
            if rule_applies(Some(&rule), supply, &full) {
                prop_assert!(rule_applies(Some(&rule), supply, &less));
            }
            // And with nothing known, only supply can remove a template.
            let none = RuleFacts::default();
            let supply_only = AppliesWhen { supply: rule.supply.clone(), ..Default::default() };
            prop_assert_eq!(
                rule_applies(Some(&rule), supply, &none),
                rule_applies(Some(&supply_only), supply, &none)
            );
        }
    }
}
