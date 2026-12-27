//! Runtime tax packs — the mapping between a [`PackDescriptor`] and the rows
//! of the extension registry (`finance::extensions`), plus the idempotent
//! install of the bundled seeds.
//!
//! One runtime pack is one extension `COUNTRY_PACK` per (family,
//! jurisdiction), because a country-pack manifest carries exactly one
//! jurisdiction. Its id is `tax.<family>.<jurisdiction lower-case>`; tax
//! groups the active packs of a family back together at read time.
//!
//! Row layout:
//! * one `REPORTING_MAP` row `tax-pack-meta` — family, display names,
//!   registration label, optional coded provider and the declared account
//!   roles;
//! * one `TAX_RATE` row per code template — `row_key` is the lower-cased
//!   code, the payload is the template (name, inclusive, components,
//!   determination rule, order). The row window is the template window; an
//!   unbounded start is [`OPEN_FROM`]. Extension windows end *exclusively*,
//!   tax-code windows *inclusively*, so the end maps by one day;
//! * `REPORTING_MAP` rows `rcm-rule.<key>` (reverse-charge rules),
//!   `itc-rule.<key>` (input-credit rules) and `composition-rate.<category>`
//!   (composition rates, one row per window), each with its own order and the
//!   source it restates. Row keys are registry slugs, so the separator is a
//!   dot. One `REPORTING_MAP` row `ewb-threshold` holds the e-way bill
//!   threshold when the pack states one;
//! * `RETURN_FORM` rows `due.<form>.<frequency>` (when a return is due, one row
//!   per window) and `file.<key>` (the published file format it follows).
//!
//! Rates stay decimal strings end to end.

use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use chrono::{Duration, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::finance::clock;
use crate::finance::extensions::install;
use crate::finance::extensions::types::{ConfigRow, ConfigRowKind, ExtensionManifest, PackRow};
use crate::tax::itc::{ItcRule, ItcWhen};
use crate::tax::pack::{
    builtin_packs, validate_pack, AccountRole, AppliesWhen, CodeTemplate, ComponentTemplate,
    CompositionRate, EwaybillThreshold, JurisdictionSpec, PackDescriptor, PackError, PackType,
};
use crate::tax::provider::{provider_for, TaxProvider};
use crate::tax::rcm::RcmRule;
use crate::tax::returns::rules::{DueRule, ReturnFile};
use crate::tax::service::db_err;
use crate::tax::withholding::Section;
use crate::tax::TaxError;

/// Extension pack id prefix owned by tax.
pub const EXT_PREFIX: &str = "tax.";
/// `row_key` of the pack metadata row.
pub const META_ROW_KEY: &str = "tax-pack-meta";
/// Stand-in start date for a template with no `effective_from`.
pub const OPEN_FROM: &str = "1900-01-01";
/// Reviewer recorded on bundled installs.
pub const SYSTEM_REVIEWER: &str = "system:bundled-tax-pack";
/// Date the bundled descriptors were last reviewed for provenance.
pub const BUNDLED_ACCESSED_ON: &str = "2026-11-18";
const META_SCHEMA: &str = "tax-pack/1";
/// `row_key` prefixes of the depth data rows.
const RCM_ROW_PREFIX: &str = "rcm-rule.";
const ITC_ROW_PREFIX: &str = "itc-rule.";
const COMPOSITION_ROW_PREFIX: &str = "composition-rate.";
const EWAYBILL_ROW_KEY: &str = "ewb-threshold";
const DUE_ROW_PREFIX: &str = "due.";
const FILE_ROW_PREFIX: &str = "file.";

/// Extension pack id for a (family, jurisdiction).
pub fn ext_pack_id(family: &str, jurisdiction: &str) -> String {
    format!("{EXT_PREFIX}{family}.{}", jurisdiction.to_ascii_lowercase())
}

/// Parse `tax.<family>.<jurisdiction>` back into (family, jurisdiction
/// lower-case). Families are slugs without dots, so the id has exactly
/// three segments.
pub fn parse_ext_pack_id(id: &str) -> Option<(String, String)> {
    let mut parts = id.split('.');
    let (tax, family, jur) = (parts.next()?, parts.next()?, parts.next()?);
    if tax != "tax" || parts.next().is_some() || family.is_empty() || jur.is_empty() {
        return None;
    }
    Some((family.to_string(), jur.to_string()))
}

fn err(msg: impl Into<String>) -> PackError {
    PackError(msg.into())
}

// ---------------------------------------------------------------------------
// Neutral stored form (decoupled from the DB row types so the mapping is
// pure and property-testable).
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct StoredRow {
    pub row_key: String,
    pub kind: ConfigRowKind,
    pub jurisdiction: String,
    pub effective_from: NaiveDate,
    /// Exclusive end (extension convention).
    pub effective_to: Option<NaiveDate>,
    pub payload: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StoredPack {
    pub ext_pack_id: String,
    pub version: String,
    pub jurisdiction: String,
    pub rows: Vec<StoredRow>,
}

impl StoredPack {
    pub fn from_manifest(m: &ExtensionManifest) -> Result<Self, PackError> {
        Ok(Self {
            ext_pack_id: m.pack_id.clone(),
            version: m.version.clone(),
            jurisdiction: m
                .jurisdiction
                .clone()
                .ok_or_else(|| err("manifest has no jurisdiction"))?,
            rows: m
                .config_rows
                .iter()
                .map(|r| StoredRow {
                    row_key: r.row_key.clone(),
                    kind: r.row_kind,
                    jurisdiction: r.jurisdiction.clone(),
                    effective_from: r.effective_from,
                    effective_to: r.effective_to,
                    payload: r.payload.clone(),
                })
                .collect(),
        })
    }

    pub fn from_rows(pack: &PackRow, rows: &[ConfigRow]) -> Result<Self, PackError> {
        Ok(Self {
            ext_pack_id: pack.pack_id.clone(),
            version: pack.pack_version.clone(),
            jurisdiction: pack
                .jurisdiction
                .clone()
                .ok_or_else(|| err("pack has no jurisdiction"))?,
            rows: rows
                .iter()
                .map(|r| StoredRow {
                    row_key: r.row_key.clone(),
                    kind: r.row_kind,
                    jurisdiction: r.jurisdiction.clone(),
                    effective_from: r.effective_from,
                    effective_to: r.effective_to,
                    payload: r.payload.clone(),
                })
                .collect(),
        })
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct MetaPayload {
    schema: String,
    family: String,
    display_name: String,
    jurisdiction_name: String,
    #[serde(default)]
    provider: Option<String>,
    registration_label: String,
    #[serde(default)]
    registration_hint: Option<String>,
    #[serde(default)]
    notes: Option<String>,
    #[serde(default)]
    approximate: bool,
    /// Left out for a tax pack, so its row is what it always was.
    #[serde(default, skip_serializing_if = "is_tax")]
    pack_type: PackType,
    account_roles: Vec<AccountRole>,
}

fn is_tax(pack_type: &PackType) -> bool {
    *pack_type == PackType::Tax
}

/// A withholding section's row payload; the window is the row's.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SectionPayload {
    #[serde(rename = "definition")]
    section: Section,
    order: u32,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RatePayload {
    /// The template code, possibly with a `{j}` placeholder.
    code: String,
    name: String,
    #[serde(default)]
    inclusive: bool,
    components: Vec<ComponentTemplate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    applies_when: Option<AppliesWhen>,
    /// Position in the descriptor, so resolution order survives storage.
    order: u32,
}

/// A reverse-charge rule's row payload: the rule without its key (the row
/// key carries it).
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RcmPayload {
    direction: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    item_category: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sac_prefix: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    party_treatment: Option<Vec<String>>,
    source_ref: String,
    order: u32,
}

/// An input-credit rule's row payload.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ItcPayload {
    when: ItcWhen,
    outcome: String,
    blocked: bool,
    reason_code: String,
    source_ref: String,
    order: u32,
}

/// A composition rate's row payload; the window is the row's.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CompositionPayload {
    rate: String,
    source_ref: String,
    order: u32,
}

/// A return due rule's row payload; the window is the row's.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DuePayload {
    #[serde(rename = "definition")]
    rule: DueRule,
    order: u32,
}

/// A pinned file format's row payload.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FilePayload {
    #[serde(rename = "definition")]
    file: ReturnFile,
    order: u32,
}

/// A stored row's window, from the inclusive window of a descriptor entry.
fn stored_window(
    from: &Option<String>,
    to: &Option<String>,
) -> Result<(String, Option<String>), PackError> {
    let from = match from {
        Some(d) => fmt_date(parse_date("effective_from", d)?),
        None => OPEN_FROM.to_string(),
    };
    let to = match to {
        Some(d) => Some(fmt_date(parse_date("effective_to", d)? + Duration::days(1))),
        None => None,
    };
    Ok((from, to))
}

fn parse_date(field: &str, s: &str) -> Result<NaiveDate, PackError> {
    NaiveDate::parse_from_str(s, "%Y-%m-%d")
        .map_err(|_| err(format!("{field} '{s}' is not a date")))
}

fn fmt_date(d: NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

fn order_of(index: usize) -> Result<u32, PackError> {
    u32::try_from(index).map_err(|_| err("too many rows"))
}

/// Slug accepted by the registry for a row key.
fn row_key_for(code: &str) -> Result<String, PackError> {
    let key = code.to_ascii_lowercase();
    let ok = !key.is_empty()
        && key.len() <= 96
        && key
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '.'))
        && key
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    if !ok {
        return Err(err(format!(
            "code '{code}' cannot be stored (use letters, digits, '-', '_' or '.')"
        )));
    }
    Ok(key)
}

// ---------------------------------------------------------------------------
// export: descriptor -> manifest
// ---------------------------------------------------------------------------

/// Options for [`export_manifest`] beyond the descriptor itself.
pub struct ExportOptions<'a> {
    /// Provenance citation recorded on every config row and the manifest.
    pub source_ref: &'a str,
    pub source_label: &'a str,
    pub accessed_on: &'a str,
    /// Mark rows reviewed at write time (the installer is the reviewer).
    pub reviewed: bool,
}

/// The extension manifest for one jurisdiction of a descriptor.
pub fn export_manifest(
    pack: &PackDescriptor,
    jurisdiction: &str,
    opts: &ExportOptions<'_>,
) -> Result<Value, PackError> {
    validate_pack(pack)?;
    let spec = pack.jurisdiction(jurisdiction).ok_or_else(|| {
        err(format!(
            "pack {} has no jurisdiction '{jurisdiction}'",
            pack.pack_id
        ))
    })?;
    let id = ext_pack_id(&pack.pack_id, jurisdiction);
    if id.len() > 64 {
        return Err(err(format!("pack id '{id}' exceeds 64 characters")));
    }
    let reviewed = opts.reviewed.then(|| pack.version.clone());
    let row = |key: &str, kind: &str, from: &str, to: Option<String>, payload: Value| -> Value {
        json!({
            "row_key": key,
            "row_kind": kind,
            "jurisdiction": spec.id,
            "effective_from": from,
            "effective_to": to,
            "payload": payload,
            "source_ref": opts.source_ref,
            "reviewed_version": reviewed,
        })
    };
    let meta = MetaPayload {
        schema: META_SCHEMA.into(),
        family: pack.pack_id.clone(),
        display_name: pack.display_name.clone(),
        jurisdiction_name: spec.name.clone(),
        provider: pack.provider.clone(),
        registration_label: pack.registration_label.clone(),
        registration_hint: pack.registration_hint.clone(),
        notes: pack.notes.clone(),
        approximate: pack.approximate,
        pack_type: pack.pack_type,
        account_roles: pack.account_roles.clone(),
    };
    let mut config_rows = vec![row(
        META_ROW_KEY,
        "REPORTING_MAP",
        OPEN_FROM,
        None,
        serde_json::to_value(&meta).map_err(|e| err(e.to_string()))?,
    )];
    for (order, t) in spec.codes.iter().enumerate() {
        let key = row_key_for(&t.code.replace("{j}", &spec.id))?;
        let from = match &t.effective_from {
            Some(d) => fmt_date(parse_date("effective_from", d)?),
            None => OPEN_FROM.to_string(),
        };
        let to = match &t.effective_to {
            Some(d) => Some(fmt_date(parse_date("effective_to", d)? + Duration::days(1))),
            None => None,
        };
        let payload = RatePayload {
            code: t.code.clone(),
            name: t.name.clone(),
            inclusive: t.inclusive,
            components: t.components.clone(),
            applies_when: t.applies_when.clone(),
            order: u32::try_from(order).map_err(|_| err("too many code templates"))?,
        };
        config_rows.push(row(
            &key,
            "TAX_RATE",
            &from,
            to,
            serde_json::to_value(&payload).map_err(|e| err(e.to_string()))?,
        ));
    }
    for (order, s) in pack.withholding_sections.iter().enumerate() {
        let from = match &s.effective_from {
            Some(d) => fmt_date(parse_date("effective_from", d)?),
            None => OPEN_FROM.to_string(),
        };
        let to = match &s.effective_to {
            Some(d) => Some(fmt_date(parse_date("effective_to", d)? + Duration::days(1))),
            None => None,
        };
        let payload = SectionPayload {
            section: Section {
                effective_from: None,
                effective_to: None,
                ..s.clone()
            },
            order: order_of(order)?,
        };
        config_rows.push(row(
            &row_key_for(&s.section)?,
            "TAX_RATE",
            &from,
            to,
            serde_json::to_value(&payload).map_err(|e| err(e.to_string()))?,
        ));
    }
    for (order, r) in pack.rcm_rules.iter().enumerate() {
        let payload = RcmPayload {
            direction: r.direction.clone(),
            item_category: r.item_category.clone(),
            sac_prefix: r.sac_prefix.clone(),
            party_treatment: r.party_treatment.clone(),
            source_ref: r.source_ref.clone(),
            order: order_of(order)?,
        };
        config_rows.push(row(
            &format!("{RCM_ROW_PREFIX}{}", r.key),
            "REPORTING_MAP",
            OPEN_FROM,
            None,
            serde_json::to_value(&payload).map_err(|e| err(e.to_string()))?,
        ));
    }
    for (order, r) in pack.itc_rules.iter().enumerate() {
        let payload = ItcPayload {
            when: r.when.clone(),
            outcome: r.outcome.clone(),
            blocked: r.blocked,
            reason_code: r.reason_code.clone(),
            source_ref: r.source_ref.clone(),
            order: order_of(order)?,
        };
        config_rows.push(row(
            &format!("{ITC_ROW_PREFIX}{}", r.key),
            "REPORTING_MAP",
            OPEN_FROM,
            None,
            serde_json::to_value(&payload).map_err(|e| err(e.to_string()))?,
        ));
    }
    for (order, r) in pack.composition_rates.iter().enumerate() {
        let from = match &r.effective_from {
            Some(d) => fmt_date(parse_date("effective_from", d)?),
            None => OPEN_FROM.to_string(),
        };
        let to = match &r.effective_to {
            Some(d) => Some(fmt_date(parse_date("effective_to", d)? + Duration::days(1))),
            None => None,
        };
        let payload = CompositionPayload {
            rate: r.rate.clone(),
            source_ref: r.source_ref.clone(),
            order: order_of(order)?,
        };
        config_rows.push(row(
            &format!("{COMPOSITION_ROW_PREFIX}{}", r.category),
            "REPORTING_MAP",
            &from,
            to,
            serde_json::to_value(&payload).map_err(|e| err(e.to_string()))?,
        ));
    }
    if let Some(threshold) = &pack.ewaybill_threshold {
        config_rows.push(row(
            EWAYBILL_ROW_KEY,
            "REPORTING_MAP",
            OPEN_FROM,
            None,
            serde_json::to_value(threshold).map_err(|e| err(e.to_string()))?,
        ));
    }
    for (order, r) in pack.return_due_rules.iter().enumerate() {
        let (from, to) = stored_window(&r.effective_from, &r.effective_to)?;
        let payload = DuePayload {
            rule: DueRule {
                effective_from: None,
                effective_to: None,
                ..r.clone()
            },
            order: order_of(order)?,
        };
        config_rows.push(row(
            &row_key_for(&format!("{DUE_ROW_PREFIX}{}.{}", r.form, r.frequency))?,
            "RETURN_FORM",
            &from,
            to,
            serde_json::to_value(&payload).map_err(|e| err(e.to_string()))?,
        ));
    }
    for (order, f) in pack.return_files.iter().enumerate() {
        let payload = FilePayload {
            file: f.clone(),
            order: order_of(order)?,
        };
        config_rows.push(row(
            &row_key_for(&format!("{FILE_ROW_PREFIX}{}", f.key))?,
            "RETURN_FORM",
            OPEN_FROM,
            None,
            serde_json::to_value(&payload).map_err(|e| err(e.to_string()))?,
        ));
    }
    let display = {
        let full = format!("{} ({})", pack.display_name, spec.name);
        if full.chars().count() <= 128 {
            full
        } else {
            pack.display_name.chars().take(128).collect()
        }
    };
    let mut capabilities = vec![json!({
        "key": format!("tax.calculate.{}.{}", pack.pack_id, spec.id.to_ascii_lowercase()),
        "level": "CALCULATION_SUPPORT",
        "effect_types": [],
        "required_scopes": ["tax:read"],
        "input_schema": {},
        "output_schema": {},
        "accounting_adapters": [],
    })];
    // A pack that knows its return forms can prepare them. It never declares
    // that it can submit one.
    if !pack.return_due_rules.is_empty() {
        capabilities.push(json!({
            "key": format!("tax.return.{}.{}", pack.pack_id, spec.id.to_ascii_lowercase()),
            "level": "RETURN_PREPARATION",
            "effect_types": [],
            "required_scopes": ["tax:read"],
            "input_schema": {},
            "output_schema": {},
            "accounting_adapters": [],
        }));
    }
    Ok(json!({
        "manifest_version": 1,
        "pack_id": id,
        "kind": "COUNTRY_PACK",
        "version": pack.version,
        "display_name": display,
        "jurisdiction": spec.id,
        "capabilities": capabilities,
        "schema_ownership": [],
        "migration_ownership": [],
        "resources": {"max_rows_per_read": 500, "max_payload_bytes": 65536, "max_eval_ms": 1000},
        "tests": [],
        "provenance": {"source_refs": [{
            "label": opts.source_label,
            "uri": opts.source_ref,
            "accessed_on": opts.accessed_on,
        }]},
        "compatibility": {"min_contract_version": 1, "max_contract_version": 1},
        "config_rows": config_rows,
    }))
}

fn bundled_opts(pack: &PackDescriptor) -> (String, String) {
    (
        format!("bundled:tax/packs/{}.json@{}", pack.pack_id, pack.version),
        "Bundled tax pack".to_string(),
    )
}

/// Manifest for a bundled pack's jurisdiction, reviewed at write time.
pub fn bundled_manifest(pack: &PackDescriptor, jurisdiction: &str) -> Result<Value, PackError> {
    let (source_ref, label) = bundled_opts(pack);
    export_manifest(
        pack,
        jurisdiction,
        &ExportOptions {
            source_ref: &source_ref,
            source_label: &label,
            accessed_on: BUNDLED_ACCESSED_ON,
            reviewed: true,
        },
    )
}

// ---------------------------------------------------------------------------
// assemble: stored rows -> descriptor
// ---------------------------------------------------------------------------

/// Every pack compiled into the binary, of either type.
fn all_bundled() -> Vec<PackDescriptor> {
    let mut packs = builtin_packs();
    packs.extend(crate::tax::withholding::bundled_packs());
    packs
}

/// Rebuild the single-jurisdiction descriptor a stored pack describes,
/// validating it for tax use (requirement 1.5).
pub fn assemble(stored: &StoredPack) -> Result<PackDescriptor, PackError> {
    let (family, jur_lc) = parse_ext_pack_id(&stored.ext_pack_id)
        .ok_or_else(|| err(format!("'{}' is not a tax pack id", stored.ext_pack_id)))?;
    if jur_lc != stored.jurisdiction.to_ascii_lowercase() {
        return Err(err(format!(
            "pack id '{}' does not match its jurisdiction '{}'",
            stored.ext_pack_id, stored.jurisdiction
        )));
    }
    let meta_row = stored
        .rows
        .iter()
        .find(|r| r.row_key == META_ROW_KEY && r.kind == ConfigRowKind::ReportingMap)
        .ok_or_else(|| err("missing tax-pack-meta row"))?;
    let meta: MetaPayload = serde_json::from_value(meta_row.payload.clone())
        .map_err(|e| err(format!("tax-pack-meta: {e}")))?;
    if meta.schema != META_SCHEMA {
        return Err(err(format!(
            "unsupported tax pack schema '{}'",
            meta.schema
        )));
    }
    if meta.family != family {
        return Err(err("tax-pack-meta family does not match the pack id"));
    }
    let mut rates: Vec<(u32, CodeTemplate)> = Vec::new();
    let mut sections: Vec<(u32, Section)> = Vec::new();
    for r in stored
        .rows
        .iter()
        .filter(|r| r.kind == ConfigRowKind::TaxRate)
    {
        let effective_from =
            (fmt_date(r.effective_from) != OPEN_FROM).then(|| fmt_date(r.effective_from));
        let effective_to = r.effective_to.map(|d| fmt_date(d - Duration::days(1)));
        if meta.pack_type == PackType::Withholding {
            let p: SectionPayload = serde_json::from_value(r.payload.clone())
                .map_err(|e| err(format!("row {}: {e}", r.row_key)))?;
            sections.push((
                p.order,
                Section {
                    effective_from,
                    effective_to,
                    ..p.section
                },
            ));
            continue;
        }
        let p: RatePayload = serde_json::from_value(r.payload.clone())
            .map_err(|e| err(format!("row {}: {e}", r.row_key)))?;
        rates.push((
            p.order,
            CodeTemplate {
                code: p.code,
                name: p.name,
                inclusive: p.inclusive,
                effective_from,
                effective_to,
                applies_when: p.applies_when,
                components: p.components,
            },
        ));
    }
    rates.sort_by_key(|(order, _)| *order);
    sections.sort_by_key(|(order, _)| *order);
    let mut rcm_rules: Vec<(u32, RcmRule)> = Vec::new();
    let mut itc_rules: Vec<(u32, ItcRule)> = Vec::new();
    let mut composition_rates: Vec<(u32, CompositionRate)> = Vec::new();
    let mut ewaybill_threshold: Option<EwaybillThreshold> = None;
    for r in stored
        .rows
        .iter()
        .filter(|r| r.kind == ConfigRowKind::ReportingMap && r.row_key != META_ROW_KEY)
    {
        let bad = |e: serde_json::Error| err(format!("row {}: {e}", r.row_key));
        if let Some(key) = r.row_key.strip_prefix(RCM_ROW_PREFIX) {
            let p: RcmPayload = serde_json::from_value(r.payload.clone()).map_err(bad)?;
            rcm_rules.push((
                p.order,
                RcmRule {
                    key: key.to_string(),
                    direction: p.direction,
                    item_category: p.item_category,
                    sac_prefix: p.sac_prefix,
                    party_treatment: p.party_treatment,
                    source_ref: p.source_ref,
                },
            ));
        } else if let Some(key) = r.row_key.strip_prefix(ITC_ROW_PREFIX) {
            let p: ItcPayload = serde_json::from_value(r.payload.clone()).map_err(bad)?;
            itc_rules.push((
                p.order,
                ItcRule {
                    key: key.to_string(),
                    when: p.when,
                    outcome: p.outcome,
                    blocked: p.blocked,
                    reason_code: p.reason_code,
                    source_ref: p.source_ref,
                },
            ));
        } else if let Some(category) = r.row_key.strip_prefix(COMPOSITION_ROW_PREFIX) {
            let p: CompositionPayload = serde_json::from_value(r.payload.clone()).map_err(bad)?;
            composition_rates.push((
                p.order,
                CompositionRate {
                    category: category.to_string(),
                    rate: p.rate,
                    effective_from: (fmt_date(r.effective_from) != OPEN_FROM)
                        .then(|| fmt_date(r.effective_from)),
                    effective_to: r.effective_to.map(|d| fmt_date(d - Duration::days(1))),
                    source_ref: p.source_ref,
                },
            ));
        } else if r.row_key == EWAYBILL_ROW_KEY {
            ewaybill_threshold = Some(serde_json::from_value(r.payload.clone()).map_err(bad)?);
        }
    }
    let mut due_rules: Vec<(u32, DueRule)> = Vec::new();
    let mut files: Vec<(u32, ReturnFile)> = Vec::new();
    for r in stored
        .rows
        .iter()
        .filter(|r| r.kind == ConfigRowKind::ReturnForm)
    {
        let bad = |e: serde_json::Error| err(format!("row {}: {e}", r.row_key));
        if r.row_key.starts_with(DUE_ROW_PREFIX) {
            let p: DuePayload = serde_json::from_value(r.payload.clone()).map_err(bad)?;
            due_rules.push((
                p.order,
                DueRule {
                    effective_from: (fmt_date(r.effective_from) != OPEN_FROM)
                        .then(|| fmt_date(r.effective_from)),
                    effective_to: r.effective_to.map(|d| fmt_date(d - Duration::days(1))),
                    ..p.rule
                },
            ));
        } else if r.row_key.starts_with(FILE_ROW_PREFIX) {
            let p: FilePayload = serde_json::from_value(r.payload.clone()).map_err(bad)?;
            files.push((p.order, p.file));
        }
    }
    due_rules.sort_by_key(|(order, _)| *order);
    files.sort_by_key(|(order, _)| *order);
    rcm_rules.sort_by_key(|(order, _)| *order);
    itc_rules.sort_by_key(|(order, _)| *order);
    composition_rates.sort_by_key(|(order, _)| *order);
    let pack = PackDescriptor {
        pack_id: family,
        version: stored.version.clone(),
        display_name: meta.display_name,
        provider: meta.provider,
        registration_label: meta.registration_label,
        registration_hint: meta.registration_hint,
        notes: meta.notes,
        approximate: meta.approximate,
        account_roles: meta.account_roles,
        rcm_rules: rcm_rules.into_iter().map(|(_, r)| r).collect(),
        itc_rules: itc_rules.into_iter().map(|(_, r)| r).collect(),
        composition_rates: composition_rates.into_iter().map(|(_, r)| r).collect(),
        ewaybill_threshold,
        return_due_rules: due_rules.into_iter().map(|(_, r)| r).collect(),
        return_files: files.into_iter().map(|(_, f)| f).collect(),
        pack_type: meta.pack_type,
        withholding_sections: sections.into_iter().map(|(_, s)| s).collect(),
        jurisdictions: vec![JurisdictionSpec {
            id: stored.jurisdiction.clone(),
            name: meta.jurisdiction_name,
            codes: rates.into_iter().map(|(_, t)| t).collect(),
        }],
    };
    validate_pack(&pack)?;
    Ok(pack)
}

// ---------------------------------------------------------------------------
// Catalog — the packs tax can use right now
// ---------------------------------------------------------------------------

/// The packs available to one entity: every active, compatible runtime pack
/// that assembled cleanly. Each descriptor covers a single jurisdiction.
#[derive(Clone, Default)]
pub struct PackCatalog {
    packs: Vec<PackDescriptor>,
    /// (extension pack id, reason) for packs that did not assemble.
    pub rejected: Vec<(String, String)>,
}

impl PackCatalog {
    pub fn from_descriptors(mut packs: Vec<PackDescriptor>) -> Self {
        packs.sort_by(|a, b| {
            (&a.pack_id, &a.jurisdictions[0].id).cmp(&(&b.pack_id, &b.jurisdictions[0].id))
        });
        Self {
            packs,
            rejected: Vec::new(),
        }
    }

    /// The compiled-in descriptors split per jurisdiction — what a freshly
    /// seeded entity serves; pure, no database.
    pub fn bundled() -> Self {
        Self::from_descriptors(split_by_jurisdiction(all_bundled()))
    }

    pub fn descriptors(&self) -> &[PackDescriptor] {
        &self.packs
    }

    /// The single-jurisdiction descriptor for (family, jurisdiction).
    pub fn descriptor(&self, family: &str, jurisdiction: &str) -> Option<&PackDescriptor> {
        self.packs
            .iter()
            .find(|p| p.pack_id == family && p.jurisdictions[0].id == jurisdiction)
    }

    pub fn provider(&self, family: &str, jurisdiction: &str) -> Option<Arc<dyn TaxProvider>> {
        self.descriptor(family, jurisdiction)
            .map(|d| provider_for(d.clone()))
    }

    /// Families with their jurisdictions merged, for catalog views. The
    /// family version is the highest member version.
    pub fn families(&self) -> Vec<PackDescriptor> {
        let mut by_family: BTreeMap<String, PackDescriptor> = BTreeMap::new();
        for p in &self.packs {
            match by_family.get_mut(&p.pack_id) {
                None => {
                    by_family.insert(p.pack_id.clone(), p.clone());
                }
                Some(acc) => {
                    acc.jurisdictions.extend(p.jurisdictions.iter().cloned());
                    if version_newer(&p.version, &acc.version) {
                        acc.version = p.version.clone();
                    }
                    for role in &p.account_roles {
                        if !acc.account_roles.iter().any(|r| r.role == role.role) {
                            acc.account_roles.push(role.clone());
                        }
                    }
                }
            }
        }
        by_family.into_values().collect()
    }
}

/// Split multi-jurisdiction descriptors into one descriptor per
/// jurisdiction (what the registry stores).
pub fn split_by_jurisdiction(packs: Vec<PackDescriptor>) -> Vec<PackDescriptor> {
    let mut out = Vec::new();
    for p in packs {
        for j in &p.jurisdictions {
            let mut single = p.clone();
            single.jurisdictions = vec![j.clone()];
            out.push(single);
        }
    }
    out
}

/// Whether `a` is a strictly newer version than `b`: dotted components
/// compare numerically when both are numbers, else as text.
pub fn version_newer(a: &str, b: &str) -> bool {
    let mut ai = a.split('.');
    let mut bi = b.split('.');
    loop {
        match (ai.next(), bi.next()) {
            (None, None) => return false,
            (Some(_), None) => return true,
            (None, Some(_)) => return false,
            (Some(x), Some(y)) => {
                let ord = match (x.parse::<u64>(), y.parse::<u64>()) {
                    (Ok(x), Ok(y)) => x.cmp(&y),
                    _ => x.cmp(y),
                };
                if ord != std::cmp::Ordering::Equal {
                    return ord == std::cmp::Ordering::Greater;
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Database access
// ---------------------------------------------------------------------------

fn ext_err(e: crate::finance::extensions::ExtensionError) -> TaxError {
    TaxError::Conflict(format!("tax pack registry: {e}"))
}

/// The tenant's legal entity — there is exactly one per tenant schema, and
/// none until the workspace has been mapped to a finance entity. Without one
/// tax serves the compiled-in packs read-only (as it always did) and cannot
/// install or activate registry packs.
pub async fn entity_for_tenant(
    tx: &sea_orm::DatabaseTransaction,
) -> Result<Option<Uuid>, TaxError> {
    use sea_orm::{DbBackend, Statement};
    let row = crate::db::observe::query_one(
        tx,
        Statement::from_string(
            DbBackend::Postgres,
            "SELECT entity_id::text AS entity_id FROM legal_entity_profile \
             ORDER BY created_at, entity_id LIMIT 1"
                .to_string(),
        ),
    )
    .await
    .map_err(db_err)?;
    let Some(row) = row else {
        return Ok(None);
    };
    let id: String = row.try_get("", "entity_id").map_err(db_err)?;
    Uuid::parse_str(&id)
        .map(Some)
        .map_err(|_| TaxError::NotFound("legal entity id".into()))
}

/// Load the active catalog for an entity: only `ACTIVATED`, compatible
/// packs, each assembled and validated; broken packs are reported in
/// `rejected` and never offered.
pub async fn load_catalog_tx(
    tx: &sea_orm::DatabaseTransaction,
    entity_id: Option<Uuid>,
) -> Result<PackCatalog, TaxError> {
    let Some(entity_id) = entity_id else {
        return Ok(PackCatalog::bundled());
    };
    let mut packs = Vec::new();
    let mut rejected = Vec::new();
    for (pack, rows) in install::active_packs_with_rows_tx(tx, entity_id, EXT_PREFIX)
        .await
        .map_err(ext_err)?
    {
        let assembled = StoredPack::from_rows(&pack, &rows).and_then(|s| assemble(&s));
        match assembled {
            Ok(d) => packs.push(d),
            Err(e) => rejected.push((pack.pack_id.clone(), e.0)),
        }
    }
    let mut catalog = PackCatalog::from_descriptors(packs);
    catalog.rejected = rejected;
    Ok(catalog)
}

/// The descriptor a registration is pinned to — read in any state, since a
/// registration stays explainable after its pack version is superseded.
pub async fn load_pinned_tx(
    tx: &sea_orm::DatabaseTransaction,
    entity_id: Option<Uuid>,
    family: &str,
    jurisdiction: &str,
    version: &str,
) -> Result<Option<PackDescriptor>, TaxError> {
    let Some(entity_id) = entity_id else {
        return Ok(PackCatalog::bundled()
            .descriptor(family, jurisdiction)
            .filter(|d| d.version == version)
            .cloned());
    };
    let id = ext_pack_id(family, jurisdiction);
    let Some((pack, rows)) = install::pack_version_with_rows_tx(tx, entity_id, &id, version)
        .await
        .map_err(ext_err)?
    else {
        return Ok(None);
    };
    StoredPack::from_rows(&pack, &rows)
        .and_then(|s| assemble(&s))
        .map(Some)
        .map_err(|e| TaxError::Conflict(format!("pack {id}@{version}: {}", e.0)))
}

/// Install any bundled pack the entity lacks (or holds only in an older
/// version), through the registry's own review and activation gates.
/// Idempotent; returns how many (pack, jurisdiction) installs ran.
///
/// Withholding packs are seeded the same way as tax packs.
pub async fn ensure_bundled_tx(
    tx: &sea_orm::DatabaseTransaction,
    entity_id: Uuid,
    today: NaiveDate,
) -> Result<usize, TaxError> {
    let installed = install::installed_versions_tx(tx, entity_id, EXT_PREFIX)
        .await
        .map_err(ext_err)?;
    let mut ran = 0;
    for pack in all_bundled() {
        for j in &pack.jurisdictions {
            let id = ext_pack_id(&pack.pack_id, &j.id);
            let mine: Vec<&(String, String, _)> =
                installed.iter().filter(|(pid, _, _)| *pid == id).collect();
            // Already here, or a newer version (user or later bundle) exists.
            if mine
                .iter()
                .any(|(_, v, _)| *v == pack.version || version_newer(v, &pack.version))
            {
                continue;
            }
            let manifest = bundled_manifest(&pack, &j.id)
                .map_err(|e| TaxError::Conflict(format!("bundled pack {id}: {}", e.0)))?;
            match install::install_reviewed_pack_tx(
                tx,
                entity_id,
                &manifest,
                SYSTEM_REVIEWER,
                today,
            )
            .await
            {
                Ok(_) => ran += 1,
                // Drift: the stored pack stays; do not brick the tenant.
                Err(e) if e.code() == crate::finance::context::error::IDEMPOTENCY_CONFLICT => {
                    tracing::error!(pack = %id, "bundled tax pack drift: {e}");
                }
                Err(e) => return Err(ext_err(e)),
            }
        }
    }
    Ok(ran)
}

fn seeded() -> &'static Mutex<HashSet<Uuid>> {
    static SEEDED: OnceLock<Mutex<HashSet<Uuid>>> = OnceLock::new();
    SEEDED.get_or_init(|| Mutex::new(HashSet::new()))
}

/// [`ensure_bundled_tx`] once per process per entity (the bundled set is
/// fixed for a binary), as its own short transaction — reads run in
/// `READ ONLY` transactions and cannot seed.
pub async fn ensure_bundled(
    registry: &crate::db::DbRegistry,
    target: crate::db::routing::Target,
) -> Result<Option<Uuid>, TaxError> {
    crate::db::with_tenant_connection::<Option<Uuid>, TaxError, _>(registry, target, |tx| {
        Box::pin(async move {
            let Some(entity) = entity_for_tenant(tx).await? else {
                return Ok(None);
            };
            let done = seeded()
                .lock()
                .map(|s| s.contains(&entity))
                .unwrap_or(false);
            if !done {
                let today = clock::today(tx, &entity).await.map_err(db_err)?;
                ensure_bundled_tx(tx, entity, today).await?;
            }
            Ok(Some(entity))
        })
    })
    .await
    .inspect(|entity| {
        if let (Some(entity), Ok(mut s)) = (entity, seeded().lock()) {
            s.insert(*entity);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::finance::extensions::manifest::parse_manifest;
    use proptest::prelude::*;
    use std::collections::HashMap;

    fn roundtrip(pack: &PackDescriptor, j: &str) -> PackDescriptor {
        let manifest = bundled_manifest(pack, j).expect("export");
        let parsed = parse_manifest(&manifest).expect("registry accepts the manifest");
        let stored = StoredPack::from_manifest(&parsed).expect("stored form");
        assemble(&stored).expect("assemble")
    }

    fn single(pack: &PackDescriptor, j: &str) -> PackDescriptor {
        let mut p = pack.clone();
        p.jurisdictions = vec![pack.jurisdiction(j).unwrap().clone()];
        p
    }

    #[test]
    fn ext_pack_ids_round_trip() {
        assert_eq!(ext_pack_id("eu-vat", "DE"), "tax.eu-vat.de");
        assert_eq!(
            parse_ext_pack_id("tax.us-sales-tax.us-ca"),
            Some(("us-sales-tax".into(), "us-ca".into()))
        );
        assert_eq!(parse_ext_pack_id("payments.x"), None);
        assert_eq!(parse_ext_pack_id("tax.a.b.c"), None);
    }

    #[test]
    fn version_order_is_numeric_per_component() {
        assert!(version_newer("2026.10.0", "2026.9.0"));
        assert!(!version_newer("2026.1.0", "2026.1.0"));
        assert!(version_newer("2026.1.1", "2026.1"));
    }

    // P1 (bundled): every bundled jurisdiction survives export -> registry
    // manifest validation -> assemble unchanged, including order, windows
    // and determination rules.
    #[test]
    fn p1_bundled_packs_round_trip_through_stored_rows() {
        for pack in builtin_packs() {
            for j in &pack.jurisdictions {
                assert_eq!(
                    roundtrip(&pack, &j.id),
                    single(&pack, &j.id),
                    "{}/{}",
                    pack.pack_id,
                    j.id
                );
            }
        }
    }

    // P3: runtime-assembled bundled packs materialize identically to the
    // compiled descriptors for every jurisdiction and a spread of dates.
    #[test]
    fn p3_runtime_materialization_matches_compiled_for_all_dates() {
        let dates = [
            None,
            Some("2000-01-01"),
            Some("2024-06-01"),
            Some("2025-09-21"),
            Some("2025-09-22"),
            Some("2026-11-18"),
            Some("2031-01-01"),
        ];
        // Each bundled pack as shipped, and the same pack with a recoverable
        // ASSET role named as the input role of every component, so the
        // input account takes the same trip through stored rows.
        let mut packs = builtin_packs();
        let with_input_roles: Vec<PackDescriptor> = packs
            .iter()
            .map(|p| {
                let mut p = p.clone();
                p.account_roles.push(AccountRole {
                    role: "RECOVERABLE".into(),
                    suggested_number: "1400".into(),
                    suggested_name: "Recoverable tax".into(),
                    account_type: "ASSET".into(),
                });
                for c in p
                    .jurisdictions
                    .iter_mut()
                    .flat_map(|j| &mut j.codes)
                    .flat_map(|t| &mut t.components)
                {
                    c.input_account_role = Some("RECOVERABLE".into());
                }
                p
            })
            .collect();
        packs.extend(with_input_roles);
        let overrides = HashMap::from([("RECOVERABLE".to_string(), "1450".to_string())]);
        for pack in packs {
            for j in &pack.jurisdictions {
                let runtime = roundtrip(&pack, &j.id);
                for map in [HashMap::new(), overrides.clone()] {
                    for d in dates {
                        let a = crate::tax::pack::materialize(&pack, &j.id, &map, d);
                        let b = crate::tax::pack::materialize(&runtime, &j.id, &map, d);
                        match (a, b) {
                            (Ok(a), Ok(b)) => assert_eq!(
                                serde_json::to_value(&a).unwrap(),
                                serde_json::to_value(&b).unwrap(),
                                "{}/{} on {d:?}",
                                pack.pack_id,
                                j.id
                            ),
                            (Err(a), Err(b)) => assert_eq!(a.0, b.0),
                            (a, b) => panic!("diverged: {a:?} vs {b:?}"),
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn assemble_rejects_unusable_packs_with_a_reason() {
        let pack = builtin_packs().into_iter().next().unwrap();
        let j = pack.jurisdictions[0].id.clone();
        let manifest = bundled_manifest(&pack, &j).unwrap();
        let mut stored = StoredPack::from_manifest(&parse_manifest(&manifest).unwrap()).unwrap();
        // Undeclared role.
        let mut bad = stored.clone();
        for r in bad
            .rows
            .iter_mut()
            .filter(|r| r.kind == ConfigRowKind::TaxRate)
        {
            r.payload["components"][0]["account_role"] = json!("NOPE");
        }
        assert!(assemble(&bad).unwrap_err().0.contains("undeclared role"));
        // Negative rate.
        let mut bad = stored.clone();
        for r in bad
            .rows
            .iter_mut()
            .filter(|r| r.kind == ConfigRowKind::TaxRate)
        {
            r.payload["components"][0]["rate"] = json!("-1");
        }
        assert!(assemble(&bad).is_err());
        // Missing meta.
        stored.rows.retain(|r| r.row_key != META_ROW_KEY);
        assert!(assemble(&stored).unwrap_err().0.contains("meta"));
    }

    fn arb_applies() -> impl Strategy<Value = Option<AppliesWhen>> {
        let cats = prop::option::of(prop::collection::vec("[a-z]{3,8}", 1..3));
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
            prop::option::of(prop::collection::vec(
                prop::sample::select(vec!["regular", "composition"]),
                1..3,
            )),
        )
            .prop_map(|(s, d, ic, nic, pt, rc, hs)| {
                let a = AppliesWhen {
                    supply: s.map(str::to_string),
                    direction: d.map(str::to_string),
                    item_category: ic,
                    not_item_category: nic,
                    party_treatment: pt.map(|v| v.into_iter().map(str::to_string).collect()),
                    reverse_charge: rc,
                    home_scheme: hs.map(|v| v.into_iter().map(str::to_string).collect()),
                };
                (a != AppliesWhen::default()).then_some(a)
            })
    }

    fn arb_window() -> impl Strategy<Value = (Option<String>, Option<String>)> {
        (
            prop::option::of((2019i32..2030, 1u32..13, 1u32..29)),
            prop::option::of(0i64..900),
        )
            .prop_map(|(from, span)| {
                let from_d = from.map(|(y, m, d)| NaiveDate::from_ymd_opt(y, m, d).unwrap());
                let to_d = match (from_d, span) {
                    (Some(f), Some(n)) => Some(f + Duration::days(n)),
                    (None, Some(n)) => {
                        Some(NaiveDate::from_ymd_opt(2024, 1, 1).unwrap() + Duration::days(n))
                    }
                    _ => None,
                };
                (from_d.map(fmt_date), to_d.map(fmt_date))
            })
    }

    fn arb_pack() -> impl Strategy<Value = PackDescriptor> {
        let template = (
            "[A-Z][A-Z0-9-]{1,8}",
            "[A-Za-z ]{1,20}",
            any::<bool>(),
            arb_window(),
            arb_applies(),
            prop::collection::vec(
                (
                    "[A-Za-z]{1,6}",
                    (0u32..100, 0u32..1000).prop_map(|(a, b)| {
                        if b % 2 == 0 {
                            format!("{a}")
                        } else {
                            format!("{a}.{b}")
                        }
                    }),
                    any::<bool>(),
                    prop::option::of(Just("INP")),
                ),
                1..3,
            ),
        );
        prop::collection::vec(template, 1..6).prop_map(|templates| {
            let codes = templates
                .into_iter()
                .enumerate()
                .map(
                    |(i, (code, name, inclusive, (from, to), applies_when, comps))| {
                        // A reverse-charge code is never inclusive, and one
                        // applied to purchases offsets every component into
                        // the recoverable account (the pack rules).
                        let reverse = applies_when
                            .as_ref()
                            .is_some_and(|a| a.reverse_charge == Some(true));
                        let on_input = applies_when
                            .as_ref()
                            .is_some_and(|a| a.direction.as_deref() == Some("INPUT"));
                        CodeTemplate {
                            code: format!("{code}{i}"),
                            name,
                            inclusive: inclusive && !reverse,
                            effective_from: from,
                            effective_to: to,
                            applies_when,
                            components: comps
                                .into_iter()
                                .map(|(n, rate, compound, input)| ComponentTemplate {
                                    name: n,
                                    rate,
                                    account_role: "OUT".into(),
                                    input_account_role: input.map(str::to_string),
                                    offset_account_role: (reverse && on_input)
                                        .then(|| "INP".to_string()),
                                    compound,
                                })
                                .collect(),
                        }
                    },
                )
                .collect();
            PackDescriptor {
                pack_id: "xx-vat".into(),
                version: "1.0.0".into(),
                display_name: "Test VAT".into(),
                provider: None,
                registration_label: "VAT ID".into(),
                registration_hint: None,
                notes: Some("note".into()),
                approximate: false,
                pack_type: PackType::Tax,
                withholding_sections: vec![],
                account_roles: vec![
                    AccountRole {
                        role: "OUT".into(),
                        suggested_number: "2200".into(),
                        suggested_name: "VAT payable".into(),
                        account_type: "LIABILITY".into(),
                    },
                    AccountRole {
                        role: "INP".into(),
                        suggested_number: "1400".into(),
                        suggested_name: "VAT recoverable".into(),
                        account_type: "ASSET".into(),
                    },
                ],
                rcm_rules: Vec::new(),
                itc_rules: Vec::new(),
                composition_rates: Vec::new(),
                ewaybill_threshold: None,
                return_due_rules: Vec::new(),
                return_files: Vec::new(),
                jurisdictions: vec![JurisdictionSpec {
                    id: "XX".into(),
                    name: "Testland".into(),
                    codes,
                }],
            }
        })
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(128))]

        /// Property 6: Pack round trip with input roles. Validates:
        /// Requirements 6.1, 6.2, 6.4, 6.6.
        ///
        /// A valid descriptor whose components name an input role survives
        /// export and assembly with every `input_account_role`, materializes
        /// the input account through the account map (else the role's
        /// suggested number), and an input role that is undeclared or not an
        /// `ASSET` is refused with a named reason, in the descriptor and in
        /// the stored rows. Every bundled pack is `2026.2.0`, `in-gst` being
        /// `2026.4.0`; of them only `in-gst` declares rate selection (and it
        /// declares input roles),
        /// each VAT and GST pack names its one recoverable `ASSET` role as the
        /// input role of every component, `us-sales-tax` names none and limits
        /// each template to `OUTPUT`, and every bundled descriptor validates
        /// and materializes identically from its compiled form and from the
        /// registry's stored rows.
        #[test]
        fn p6_input_roles_round_trip(pack in arb_pack(), pick in any::<prop::sample::Index>(), mapped in prop::option::of("[0-9]{4}")) {
            prop_assume!(validate_pack(&pack).is_ok());
            let manifest = bundled_manifest(&pack, "XX").expect("export");
            let stored = StoredPack::from_manifest(&parse_manifest(&manifest).unwrap()).unwrap();
            let assembled = assemble(&stored).unwrap();
            prop_assert_eq!(&assembled, &pack);
            let roles = |p: &PackDescriptor| -> Vec<Option<String>> {
                p.jurisdictions[0].codes.iter()
                    .flat_map(|c| c.components.iter().map(|k| k.input_account_role.clone()))
                    .collect()
            };
            prop_assert_eq!(roles(&assembled), roles(&pack));

            let mut map = HashMap::new();
            if let Some(n) = &mapped {
                map.insert("INP".to_string(), n.clone());
            }
            let expected_input = mapped.clone().unwrap_or_else(|| "1400".to_string());
            let materialized = crate::tax::pack::materialize(&assembled, "XX", &map, None).unwrap();
            for (spec, template) in materialized.iter().zip(&pack.jurisdictions[0].codes) {
                for (c, t) in spec.components.iter().zip(&template.components) {
                    prop_assert_eq!(&c.account_number, "2200");
                    prop_assert_eq!(
                        c.input_account_number.clone(),
                        t.input_account_role.as_ref().map(|_| expected_input.clone())
                    );
                }
            }

            for (bad_role, reason) in [("NOPE", "must be a declared ASSET role"), ("OUT", "must be a declared ASSET role")] {
                let mut bad = pack.clone();
                let total: usize = bad.jurisdictions[0].codes.iter().map(|c| c.components.len()).sum();
                let mut at = pick.index(total);
                'found: for t in &mut bad.jurisdictions[0].codes {
                    for c in &mut t.components {
                        if at == 0 {
                            c.input_account_role = Some(bad_role.to_string());
                            break 'found;
                        }
                        at -= 1;
                    }
                }
                let err = validate_pack(&bad).unwrap_err().0;
                prop_assert!(err.contains(reason) && err.contains(bad_role), "{}", err);

                let mut rows = stored.clone();
                let target = rows.rows.iter_mut().find(|r| r.kind == ConfigRowKind::TaxRate).unwrap();
                target.payload["components"][0]["input_account_role"] = json!(bad_role);
                let err = assemble(&rows).unwrap_err().0;
                prop_assert!(err.contains(reason), "{}", err);
            }

            for bundled in builtin_packs() {
                let version = if bundled.pack_id == "in-gst" { "2026.4.0" } else { "2026.2.0" };
                prop_assert_eq!(bundled.version.as_str(), version, "{}", bundled.pack_id);
                let determining = bundled.pack_id == "in-gst";
                let input_roles: Vec<Option<&str>> = bundled.jurisdictions.iter()
                    .flat_map(|j| &j.codes)
                    .flat_map(|t| &t.components)
                    .map(|c| c.input_account_role.as_deref())
                    .collect();
                match bundled.pack_id.as_str() {
                    "eu-vat" | "uk-vat" | "gcc-vat" | "au-nz-gst" => {
                        let recoverable = if bundled.pack_id == "au-nz-gst" { "GST_RECOVERABLE" } else { "VAT_RECOVERABLE" };
                        let assets: Vec<&str> = bundled.account_roles.iter()
                            .filter(|r| r.account_type == "ASSET")
                            .map(|r| r.role.as_str())
                            .collect();
                        prop_assert_eq!(assets, vec![recoverable], "{}", bundled.pack_id);
                        prop_assert!(input_roles.iter().all(|r| *r == Some(recoverable)), "{}", bundled.pack_id);
                    }
                    "us-sales-tax" => {
                        prop_assert!(input_roles.iter().all(Option::is_none), "{}", bundled.pack_id);
                        prop_assert!(
                            bundled.jurisdictions.iter().flat_map(|j| &j.codes).all(|t| {
                                t.applies_when.as_ref().and_then(|a| a.direction.as_deref()) == Some("OUTPUT")
                            }),
                            "{}",
                            bundled.pack_id
                        );
                    }
                    _ => {}
                }
                prop_assert_eq!(
                    crate::tax::pack::declares_rate_selection(&bundled),
                    determining,
                    "{}",
                    bundled.pack_id
                );
                let has_input_role = bundled.jurisdictions.iter()
                    .flat_map(|j| &j.codes)
                    .flat_map(|t| &t.components)
                    .any(|c| c.input_account_role.is_some());
                prop_assert!(has_input_role || !determining, "{}", bundled.pack_id);
                prop_assert!(validate_pack(&bundled).is_ok(), "{}", bundled.pack_id);
                for j in &bundled.jurisdictions {
                    // A registry install carries one jurisdiction of the pack.
                    let mut compiled = bundled.clone();
                    compiled.jurisdictions.retain(|k| k.id == j.id);
                    let stored = StoredPack::from_manifest(
                        &parse_manifest(&bundled_manifest(&bundled, &j.id).unwrap()).unwrap(),
                    )
                    .unwrap();
                    let runtime = assemble(&stored).unwrap();
                    prop_assert_eq!(&runtime, &compiled);
                    for on in [None, Some("2024-01-01"), Some("2026-01-01")] {
                        let from_runtime = crate::tax::pack::materialize(&runtime, &j.id, &HashMap::new(), on).unwrap();
                        let from_compiled = crate::tax::pack::materialize(&bundled, &j.id, &HashMap::new(), on).unwrap();
                        prop_assert_eq!(
                            serde_json::to_value(&from_runtime).unwrap(),
                            serde_json::to_value(&from_compiled).unwrap()
                        );
                    }
                }
            }
        }

        // P1 + P2: for any valid descriptor, the exported manifest passes the
        // registry's closed-schema validator and assembles back unchanged.
        #[test]
        fn p1_p2_descriptor_survives_registry_storage(pack in arb_pack()) {
            prop_assume!(validate_pack(&pack).is_ok());
            let manifest = bundled_manifest(&pack, "XX").expect("export");
            let parsed = parse_manifest(&manifest).expect("closed-schema manifest");
            prop_assert!(parsed.schema_ownership.is_empty() && parsed.migration_ownership.is_empty());
            let stored = StoredPack::from_manifest(&parsed).unwrap();
            prop_assert_eq!(assemble(&stored).unwrap(), pack);
        }
    }

    fn arb_strings(choices: &'static [&'static str]) -> impl Strategy<Value = Option<Vec<String>>> {
        prop::option::of(prop::collection::vec(
            prop::sample::select(choices.to_vec()),
            1..3,
        ))
        .prop_map(|o| o.map(|v| v.into_iter().map(String::from).collect()))
    }

    fn arb_rcm_rules() -> impl Strategy<Value = Vec<RcmRule>> {
        prop::collection::vec(
            (
                prop::sample::select(vec!["INPUT", "OUTPUT"]),
                arb_strings(&["gst-5", "gst-18", "food"]),
                arb_strings(&["99", "9965", "99821", "99833333"]),
                arb_strings(&["registered", "unregistered", "composition"]),
                "[A-Za-z0-9 .,()/-]{1,40}",
            ),
            0..4,
        )
        .prop_map(|rules| {
            rules
                .into_iter()
                .enumerate()
                .map(|(i, (direction, category, sac, party, source))| RcmRule {
                    key: format!("rule-{i}"),
                    direction: direction.into(),
                    item_category: category,
                    sac_prefix: sac,
                    party_treatment: party,
                    source_ref: format!("s{source}"),
                })
                .collect()
        })
    }

    fn arb_itc_rules() -> impl Strategy<Value = Vec<ItcRule>> {
        prop::collection::vec(
            (
                arb_strings(&["gst-5", "gst-18"]),
                arb_strings(&["8703", "99633", "9954", "87"]),
                arb_strings(&["registered", "unregistered"]),
                any::<bool>(),
                "[a-z0-9_]{1,20}",
            ),
            0..4,
        )
        .prop_map(|rules| {
            rules
                .into_iter()
                .enumerate()
                .map(|(i, (category, hsn, party, blocked, reason))| {
                    let named = category.is_some() || hsn.is_some() || party.is_some();
                    ItcRule {
                        key: format!("rule-{i}"),
                        when: ItcWhen {
                            item_category: category,
                            // A rule names at least one fact.
                            hsn_prefix: if named {
                                hsn
                            } else {
                                Some(vec!["8703".into()])
                            },
                            party_treatment: party,
                        },
                        outcome: "INELIGIBLE".into(),
                        blocked,
                        reason_code: reason,
                        source_ref: format!("s{i}"),
                    }
                })
                .collect()
        })
    }

    /// Zero to four sections with distinct names, any window, payee split and
    /// thresholds.
    fn arb_sections() -> impl Strategy<Value = Vec<Section>> {
        use crate::tax::withholding::{
            Base, Direction, Event, RateFor, Rounding, RoundingMode, SectionRate,
        };
        let one = (
            0u32..=100,
            any::<bool>(),
            prop::option::of(0u32..1_000_000),
            prop::option::of(0u32..1_000_000),
            (prop::option::of(0i64..400), prop::option::of(0i64..400)),
            any::<bool>(),
        );
        prop::collection::vec(one, 0..5).prop_map(|rows| {
            let first = NaiveDate::from_ymd_opt(2025, 4, 1).unwrap();
            rows.into_iter()
                .enumerate()
                .map(
                    |(i, (percent, by_kind, single, year, (from, days), collect))| {
                        let start = from.map(|d| first + Duration::days(d));
                        let rate = |deductee_kind, rate: u32| SectionRate {
                            deductee_kind,
                            rate: rate.to_string(),
                        };
                        Section {
                            section: format!("Sec-{i}"),
                            name: format!("Section {i}"),
                            direction: if collect {
                                Direction::Collect
                            } else {
                                Direction::Deduct
                            },
                            events: if collect {
                                vec![Event::Invoice]
                            } else {
                                vec![Event::Bill, Event::VendorPayment]
                            },
                            rates: if by_kind {
                                vec![
                                    rate(RateFor::Other, percent),
                                    rate(RateFor::IndividualHuf, 1),
                                ]
                            } else {
                                vec![rate(RateFor::Any, percent)]
                            },
                            no_pan_rate: "20".into(),
                            threshold_single: single.map(|v| v.to_string()),
                            threshold_aggregate: year.map(|v| v.to_string()),
                            base: if collect {
                                Base::DocumentTotal
                            } else {
                                Base::TaxableValue
                            },
                            rounding: Rounding {
                                increment: "1".into(),
                                mode: RoundingMode::HalfUp,
                            },
                            account_role: "OUT".into(),
                            effective_from: start.map(fmt_date),
                            effective_to: days
                                .map(|d| fmt_date(start.unwrap_or(first) + Duration::days(d))),
                            source_ref: "test".into(),
                        }
                    },
                )
                .collect()
        })
    }

    /// Composition rates: for each chosen category one to three windows that
    /// follow one another without overlapping, the first and last possibly
    /// open.
    fn arb_composition_rates() -> impl Strategy<Value = Vec<CompositionRate>> {
        let category =
            prop::sample::select(vec!["manufacturer", "trader", "restaurant", "services"]);
        let windows = prop::collection::vec(1i64..400, 1..4);
        let rate = (0u32..100, 0u32..1000).prop_map(|(a, b)| {
            if b % 2 == 0 {
                format!("{a}")
            } else {
                format!("{a}.{b}")
            }
        });
        prop::collection::btree_map(
            category,
            (
                windows,
                prop::option::of(2019i32..2026),
                any::<bool>(),
                rate,
            ),
            0..4,
        )
        .prop_map(|by_category| {
            let mut out = Vec::new();
            for (category, (lengths, first_year, open_end, rate)) in by_category {
                let mut start = first_year.map(|y| NaiveDate::from_ymd_opt(y, 4, 1).unwrap());
                let last = lengths.len() - 1;
                for (i, days) in lengths.into_iter().enumerate() {
                    let from = start;
                    let to = (i < last || !open_end).then(|| {
                        from.unwrap_or_else(|| NaiveDate::from_ymd_opt(2018, 1, 1).unwrap())
                            + Duration::days(days)
                    });
                    start = to.map(|d| d + Duration::days(1));
                    out.push(CompositionRate {
                        category: category.to_string(),
                        rate: rate.clone(),
                        effective_from: from.map(fmt_date),
                        effective_to: to.map(fmt_date),
                        source_ref: format!("rule 7 window {i}"),
                    });
                }
            }
            out
        })
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(128))]

        /// Property 1: Pack round trip with depth fields. Validates:
        /// Requirements 1.2, 1.3, 1.4.
        ///
        /// A valid descriptor whose templates name offset roles and a
        /// `home_scheme`, and which carries reverse-charge rules, input-credit
        /// rules and composition rates, survives export to registry rows and
        /// assembly back unchanged, in rule order, with each composition
        /// window. A withholding pack's sections survive the same way, with
        /// their windows (requirement 7.1).
        #[test]
        fn property_1_pack_round_trip_with_depth_fields(
            mut pack in arb_pack(),
            rcm in arb_rcm_rules(),
            itc in arb_itc_rules(),
            rates in arb_composition_rates(),
            threshold in prop::option::of(1u32..10_000_000),
            sections in arb_sections(),
        ) {
            let mut withholding = pack.clone();
            withholding.pack_type = PackType::Withholding;
            for j in &mut withholding.jurisdictions {
                j.codes.clear();
            }
            withholding.withholding_sections = sections;
            let manifest = bundled_manifest(&withholding, "XX").expect("export");
            let parsed = parse_manifest(&manifest).expect("the registry accepts the sections");
            let stored = StoredPack::from_manifest(&parsed).unwrap();
            prop_assert_eq!(assemble(&stored).unwrap(), withholding);

            pack.rcm_rules = rcm;
            pack.itc_rules = itc;
            pack.composition_rates = rates;
            pack.ewaybill_threshold = threshold.map(|n| EwaybillThreshold {
                amount: n.to_string(),
                source_ref: "test".into(),
            });
            prop_assume!(validate_pack(&pack).is_ok());
            let manifest = bundled_manifest(&pack, "XX").expect("export");
            let parsed = parse_manifest(&manifest).expect("the registry accepts the depth rows");
            let stored = StoredPack::from_manifest(&parsed).unwrap();
            prop_assert_eq!(assemble(&stored).unwrap(), pack);
        }
    }

    #[test]
    fn depth_rows_that_are_malformed_are_refused_with_their_row_named() {
        let mut pack = builtin_packs()
            .into_iter()
            .find(|p| p.pack_id == "in-gst")
            .unwrap();
        pack.jurisdictions.retain(|j| j.id == "IN");
        let stored = StoredPack::from_manifest(
            &parse_manifest(&bundled_manifest(&pack, "IN").unwrap()).unwrap(),
        )
        .unwrap();
        let row = |prefix: &str| {
            stored
                .rows
                .iter()
                .position(|r| r.row_key.starts_with(prefix))
                .unwrap_or_else(|| panic!("a {prefix} row"))
        };

        let mut bad = stored.clone();
        let i = row(RCM_ROW_PREFIX);
        bad.rows[i].payload["direction"] = json!("SIDEWAYS");
        assert!(assemble(&bad)
            .unwrap_err()
            .0
            .contains("direction 'SIDEWAYS'"));

        let mut bad = stored.clone();
        bad.rows[row(RCM_ROW_PREFIX)].payload["surprise"] = json!(1);
        assert!(assemble(&bad).unwrap_err().0.contains("rcm-rule."));

        let mut bad = stored.clone();
        bad.rows[row(ITC_ROW_PREFIX)].payload["outcome"] = json!("ELIGIBLE");
        assert!(assemble(&bad).unwrap_err().0.contains("outcome 'ELIGIBLE'"));

        let mut bad = stored.clone();
        bad.rows[row(ITC_ROW_PREFIX)].payload["when"] = json!({});
        assert!(assemble(&bad).unwrap_err().0.contains("at least one fact"));

        let mut bad = stored.clone();
        bad.rows[row(COMPOSITION_ROW_PREFIX)].payload["rate"] = json!("-1");
        assert!(assemble(&bad).unwrap_err().0.contains("composition rate"));

        let mut bad = stored.clone();
        let i = row(COMPOSITION_ROW_PREFIX);
        bad.rows[i].row_key = format!("{COMPOSITION_ROW_PREFIX}wholesaler");
        assert!(assemble(&bad).unwrap_err().0.contains("wholesaler"));

        // An unrecognised reporting row is not a depth row and is ignored.
        let mut other = stored.clone();
        let mut extra = other.rows[row(RCM_ROW_PREFIX)].clone();
        extra.row_key = "something-else".into();
        extra.payload = json!({"free": "form"});
        other.rows.push(extra);
        assert_eq!(assemble(&other).unwrap(), assemble(&stored).unwrap());
    }
}
