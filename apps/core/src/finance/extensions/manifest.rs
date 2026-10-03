//! Manifest parsing + validation — the trust boundary for §15.5.
//!
//! `parse_manifest` is a CLOSED-schema validator: every object level has
//! an exhaustive allowed-key set and any unknown field is refused — so
//! no manifest can smuggle a `sql`, `native_*`, `executable`, or
//! `plugin` surface. Combined with `ExtensionKind` (exactly
//! TRUSTED_MODULE + COUNTRY_PACK), arbitrary code or SQL under
//! application DB credentials is architecturally impossible to express.
//!
//! COUNTRY_PACK manifests are data-only: `schema_ownership`,
//! `migration_ownership` and `module_entry` must be empty — packs own
//! nothing but effective-dated config rows.

use chrono::NaiveDate;
use serde_json::{Map, Value};

use super::error::ExtensionError;
use super::types::*;

/// Compile-time allowlist of trusted module entries a TRUSTED_MODULE
/// manifest may name. The binary's compiled modules only — the manifest
/// describes an entry that already exists; it can never create one.
pub const TRUSTED_MODULES: &[&str] = &["tax.pack", "finance.integrations.payments"];

fn field_missing(path: &str) -> ExtensionError {
    ExtensionError::forbidden(format!("manifest_field_missing:{path}"))
}

fn field_invalid(path: &str) -> ExtensionError {
    ExtensionError::forbidden(format!("manifest_field_invalid:{path}"))
}

/// Deny-unknown-field check — the backbone of the trust boundary.
fn closed(obj: &Map<String, Value>, allowed: &[&str], at: &str) -> Result<(), ExtensionError> {
    for key in obj.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(ExtensionError::forbidden(format!(
                "manifest_unknown_field:{at}.{key}"
            )));
        }
    }
    Ok(())
}

fn req_obj<'a>(v: &'a Value, path: &str) -> Result<&'a Map<String, Value>, ExtensionError> {
    v.as_object().ok_or_else(|| field_invalid(path))
}

fn req_str<'a>(v: &'a Value, path: &str) -> Result<&'a str, ExtensionError> {
    v.as_str().ok_or_else(|| field_invalid(path))
}

fn opt_str<'a>(v: &'a Value, path: &str) -> Result<Option<&'a str>, ExtensionError> {
    match v {
        Value::Null => Ok(None),
        _ => req_str(v, path).map(Some),
    }
}

fn str_token(v: &Value, path: &str, max: usize) -> Result<String, ExtensionError> {
    let s = req_str(v, path)?;
    let t = s.trim();
    if t.is_empty() || t.len() > max {
        return Err(field_invalid(path));
    }
    Ok(t.to_string())
}

fn req_arr<'a>(v: &'a Value, path: &str) -> Result<&'a [Value], ExtensionError> {
    v.as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| field_invalid(path))
}

fn str_list(
    v: &Value,
    path: &str,
    max_items: usize,
    max_len: usize,
) -> Result<Vec<String>, ExtensionError> {
    let arr = req_arr(v, path)?;
    if arr.len() > max_items {
        return Err(field_invalid(path));
    }
    arr.iter()
        .enumerate()
        .map(|(i, item)| str_token(item, &format!("{path}[{i}]"), max_len))
        .collect()
}

fn u32_of(v: &Value, path: &str) -> Result<u32, ExtensionError> {
    v.as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| field_invalid(path))
}

fn i32_of(v: &Value, path: &str) -> Result<i32, ExtensionError> {
    v.as_i64()
        .and_then(|n| i32::try_from(n).ok())
        .ok_or_else(|| field_invalid(path))
}

fn i64_of(v: &Value, path: &str) -> Result<i64, ExtensionError> {
    v.as_i64().ok_or_else(|| field_invalid(path))
}

fn get<'a>(
    obj: &'a Map<String, Value>,
    key: &str,
    path: &str,
) -> Result<&'a Value, ExtensionError> {
    obj.get(key)
        .ok_or_else(|| field_missing(&format!("{path}.{key}")))
}

/// pack_id / row_key / capability keys: lowercase slug characters only.
fn is_slug(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 96
        && s.chars().all(|c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_' || c == '.'
        })
        && s.chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

/// Jurisdiction: ISO-3166 alpha-2 or `XX-YY` subdivision form.
fn is_jurisdiction(s: &str) -> bool {
    (2..=10).contains(&s.len())
        && s.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '-')
}

fn date_of(v: &Value, path: &str) -> Result<NaiveDate, ExtensionError> {
    let s = req_str(v, path)?;
    NaiveDate::parse_from_str(s, "%Y-%m-%d").map_err(|_| field_invalid(path))
}

fn opt_date_of(v: &Value, path: &str) -> Result<Option<NaiveDate>, ExtensionError> {
    match v {
        Value::Null => Ok(None),
        _ => date_of(v, path).map(Some),
    }
}

fn parse_capability(v: &Value, i: usize) -> Result<CapabilityDecl, ExtensionError> {
    let at = format!("capabilities[{i}]");
    let obj = req_obj(v, &at)?;
    closed(
        obj,
        &[
            "key",
            "level",
            "effect_types",
            "required_scopes",
            "input_schema",
            "output_schema",
            "accounting_adapters",
        ],
        &at,
    )?;
    let key = str_token(get(obj, "key", &at)?, &format!("{at}.key"), 96)?;
    if !is_slug(&key) {
        return Err(field_invalid(&format!("{at}.key")));
    }
    let level_s = req_str(get(obj, "level", &at)?, &format!("{at}.level"))?;
    let level =
        CapabilityLevel::parse(level_s).ok_or_else(|| field_invalid(&format!("{at}.level")))?;
    let effect_types = str_list(
        get(obj, "effect_types", &at)?,
        &format!("{at}.effect_types"),
        64,
        64,
    )?;
    let required_scopes = str_list(
        get(obj, "required_scopes", &at)?,
        &format!("{at}.required_scopes"),
        64,
        64,
    )?;
    let input_schema = get(obj, "input_schema", &at)?.clone();
    req_obj(&input_schema, &format!("{at}.input_schema"))?;
    let output_schema = get(obj, "output_schema", &at)?.clone();
    req_obj(&output_schema, &format!("{at}.output_schema"))?;
    let accounting_adapters = str_list(
        get(obj, "accounting_adapters", &at)?,
        &format!("{at}.accounting_adapters"),
        64,
        96,
    )?;
    Ok(CapabilityDecl {
        key,
        level,
        effect_types,
        required_scopes,
        input_schema,
        output_schema,
        accounting_adapters,
    })
}

fn parse_config_row(v: &Value, i: usize) -> Result<ConfigRowSpec, ExtensionError> {
    let at = format!("config_rows[{i}]");
    let obj = req_obj(v, &at)?;
    closed(
        obj,
        &[
            "row_key",
            "row_kind",
            "jurisdiction",
            "effective_from",
            "effective_to",
            "payload",
            "source_ref",
            "reviewed_version",
        ],
        &at,
    )?;
    let row_key = str_token(get(obj, "row_key", &at)?, &format!("{at}.row_key"), 96)?;
    if !is_slug(&row_key) {
        return Err(field_invalid(&format!("{at}.row_key")));
    }
    let kind_s = req_str(get(obj, "row_kind", &at)?, &format!("{at}.row_kind"))?;
    let row_kind =
        ConfigRowKind::parse(kind_s).ok_or_else(|| field_invalid(&format!("{at}.row_kind")))?;
    let jurisdiction = str_token(
        get(obj, "jurisdiction", &at)?,
        &format!("{at}.jurisdiction"),
        10,
    )?;
    if !is_jurisdiction(&jurisdiction) {
        return Err(field_invalid(&format!("{at}.jurisdiction")));
    }
    let effective_from = date_of(
        get(obj, "effective_from", &at)?,
        &format!("{at}.effective_from"),
    )?;
    let effective_to = opt_date_of(
        get(obj, "effective_to", &at)?,
        &format!("{at}.effective_to"),
    )?;
    if let Some(to) = effective_to {
        if to <= effective_from {
            return Err(field_invalid(&format!("{at}.effective_to")));
        }
    }
    let payload = get(obj, "payload", &at)?.clone();
    req_obj(&payload, &format!("{at}.payload"))?;
    let source_ref = str_token(
        get(obj, "source_ref", &at)?,
        &format!("{at}.source_ref"),
        256,
    )?;
    // Optional key: absent = unreviewed (activation blocks until
    // `extensions.config.review` stamps it); present = reviewed at
    // write time by the writer principal.
    let reviewed_version = match obj.get("reviewed_version") {
        Some(v) => opt_str(v, &format!("{at}.reviewed_version"))?.map(|s| s.to_string()),
        None => None,
    };
    Ok(ConfigRowSpec {
        row_key,
        row_kind,
        jurisdiction,
        effective_from,
        effective_to,
        payload,
        source_ref,
        reviewed_version,
    })
}

/// Parse + validate a manifest JSON value into the typed
/// `ExtensionManifest`. Refuses: unknown fields anywhere, untrusted
/// kinds, malformed fields, TRUSTED_MODULE entries outside
/// `TRUSTED_MODULES`, COUNTRY_PACK schema/migration ownership.
pub fn parse_manifest(v: &Value) -> Result<ExtensionManifest, ExtensionError> {
    let obj = req_obj(v, "manifest")?;
    closed(
        obj,
        &[
            "manifest_version",
            "pack_id",
            "kind",
            "version",
            "display_name",
            "jurisdiction",
            "module_entry",
            "capabilities",
            "schema_ownership",
            "migration_ownership",
            "resources",
            "tests",
            "provenance",
            "compatibility",
            "config_rows",
        ],
        "manifest",
    )?;

    let manifest_version = u32_of(
        get(obj, "manifest_version", "manifest")?,
        "manifest.manifest_version",
    )?;
    if manifest_version != 1 {
        return Err(field_invalid("manifest.manifest_version"));
    }

    let pack_id = str_token(get(obj, "pack_id", "manifest")?, "manifest.pack_id", 64)?;
    if !is_slug(&pack_id) {
        return Err(field_invalid("manifest.pack_id"));
    }

    let kind_s = req_str(get(obj, "kind", "manifest")?, "manifest.kind")?;
    let kind = ExtensionKind::parse(kind_s)
        .ok_or_else(|| ExtensionError::forbidden(format!("untrusted_kind:{kind_s}")))?;

    let version = str_token(get(obj, "version", "manifest")?, "manifest.version", 32)?;
    let display_name = str_token(
        get(obj, "display_name", "manifest")?,
        "manifest.display_name",
        128,
    )?;

    // `jurisdiction`, `module_entry` and `config_rows` are optional
    // keys — absent reads as null / empty. (The closed() check above
    // already refuses any OTHER key, so absence is unambiguous.)
    let jurisdiction = match obj.get("jurisdiction") {
        Some(v) => opt_str(v, "manifest.jurisdiction")?.map(|s| s.to_string()),
        None => None,
    };
    if let Some(j) = &jurisdiction {
        if !is_jurisdiction(j) {
            return Err(field_invalid("manifest.jurisdiction"));
        }
    }

    let module_entry = match obj.get("module_entry") {
        Some(v) => opt_str(v, "manifest.module_entry")?.map(|s| s.to_string()),
        None => None,
    };

    let caps_v = get(obj, "capabilities", "manifest")?;
    let caps_arr = req_arr(caps_v, "manifest.capabilities")?;
    if caps_arr.is_empty() {
        return Err(field_invalid("manifest.capabilities"));
    }
    let mut capabilities = Vec::with_capacity(caps_arr.len());
    let mut seen_keys = std::collections::HashSet::new();
    for (i, c) in caps_arr.iter().enumerate() {
        let cap = parse_capability(c, i)?;
        if !seen_keys.insert(cap.key.clone()) {
            return Err(field_invalid("manifest.capabilities"));
        }
        capabilities.push(cap);
    }

    let schema_ownership = str_list(
        get(obj, "schema_ownership", "manifest")?,
        "manifest.schema_ownership",
        64,
        96,
    )?;
    let migration_ownership = str_list(
        get(obj, "migration_ownership", "manifest")?,
        "manifest.migration_ownership",
        64,
        96,
    )?;

    let res = req_obj(get(obj, "resources", "manifest")?, "manifest.resources")?;
    closed(
        res,
        &["max_rows_per_read", "max_payload_bytes", "max_eval_ms"],
        "manifest.resources",
    )?;
    let resources = ResourceLimits {
        max_rows_per_read: i32_of(
            get(res, "max_rows_per_read", "manifest.resources")?,
            "manifest.resources.max_rows_per_read",
        )?,
        max_payload_bytes: i32_of(
            get(res, "max_payload_bytes", "manifest.resources")?,
            "manifest.resources.max_payload_bytes",
        )?,
        max_eval_ms: i64_of(
            get(res, "max_eval_ms", "manifest.resources")?,
            "manifest.resources.max_eval_ms",
        )?,
    };
    if !(1..=5_000).contains(&resources.max_rows_per_read)
        || !(1..=262_144).contains(&resources.max_payload_bytes)
        || !(1..=30_000).contains(&resources.max_eval_ms)
    {
        return Err(field_invalid("manifest.resources"));
    }

    let tests = str_list(get(obj, "tests", "manifest")?, "manifest.tests", 128, 128)?;

    let prov = req_obj(get(obj, "provenance", "manifest")?, "manifest.provenance")?;
    closed(prov, &["source_refs"], "manifest.provenance")?;
    let refs_arr = req_arr(
        get(prov, "source_refs", "manifest.provenance")?,
        "manifest.provenance.source_refs",
    )?;
    if refs_arr.is_empty() {
        return Err(field_invalid("manifest.provenance.source_refs"));
    }
    let mut source_refs = Vec::with_capacity(refs_arr.len());
    for (i, r) in refs_arr.iter().enumerate() {
        let at = format!("manifest.provenance.source_refs[{i}]");
        let robj = req_obj(r, &at)?;
        closed(robj, &["label", "uri", "accessed_on"], &at)?;
        source_refs.push(SourceRef {
            label: str_token(get(robj, "label", &at)?, &format!("{at}.label"), 128)?,
            uri: str_token(get(robj, "uri", &at)?, &format!("{at}.uri"), 512)?,
            accessed_on: str_token(
                get(robj, "accessed_on", &at)?,
                &format!("{at}.accessed_on"),
                10,
            )?,
        });
    }

    let compat = req_obj(
        get(obj, "compatibility", "manifest")?,
        "manifest.compatibility",
    )?;
    closed(
        compat,
        &["min_contract_version", "max_contract_version"],
        "manifest.compatibility",
    )?;
    let compatibility = CompatRange {
        min_contract_version: u32_of(
            get(compat, "min_contract_version", "manifest.compatibility")?,
            "manifest.compatibility.min_contract_version",
        )?,
        max_contract_version: u32_of(
            get(compat, "max_contract_version", "manifest.compatibility")?,
            "manifest.compatibility.max_contract_version",
        )?,
    };
    if compatibility.min_contract_version < 1
        || compatibility.min_contract_version > compatibility.max_contract_version
    {
        return Err(field_invalid("manifest.compatibility"));
    }

    let rows_arr = match obj.get("config_rows") {
        Some(v) => req_arr(v, "manifest.config_rows")?,
        None => &[],
    };
    let mut config_rows = Vec::with_capacity(rows_arr.len());
    let mut seen_rows = std::collections::HashSet::new();
    for (i, r) in rows_arr.iter().enumerate() {
        let row = parse_config_row(r, i)?;
        if !seen_rows.insert((row.row_key.clone(), row.effective_from)) {
            return Err(field_invalid("manifest.config_rows"));
        }
        config_rows.push(row);
    }

    // Trust-tier invariants.
    match kind {
        ExtensionKind::CountryPack => {
            if jurisdiction.is_none() {
                return Err(field_missing("manifest.jurisdiction"));
            }
            if module_entry.is_some() {
                return Err(ExtensionError::forbidden(
                    "manifest_unknown_field:manifest.module_entry",
                ));
            }
            if !schema_ownership.is_empty() {
                return Err(ExtensionError::forbidden(
                    "untrusted_schema_ownership:country_pack owns no schema",
                ));
            }
            if !migration_ownership.is_empty() {
                return Err(ExtensionError::forbidden(
                    "untrusted_migration_ownership:country_pack owns no migrations",
                ));
            }
            if config_rows.is_empty() {
                return Err(field_invalid("manifest.config_rows"));
            }
            let pack_j = jurisdiction.as_deref().unwrap_or_default();
            for row in &config_rows {
                if row.jurisdiction != pack_j {
                    return Err(field_invalid("manifest.config_rows"));
                }
            }
        }
        ExtensionKind::TrustedModule => {
            let entry = module_entry
                .as_deref()
                .ok_or_else(|| field_missing("manifest.module_entry"))?;
            if !TRUSTED_MODULES.contains(&entry) {
                return Err(ExtensionError::forbidden(format!(
                    "untrusted_module:{entry}"
                )));
            }
            if !config_rows.is_empty() {
                return Err(field_invalid("manifest.config_rows"));
            }
        }
    }

    Ok(ExtensionManifest {
        manifest_version,
        pack_id,
        kind,
        version,
        display_name,
        jurisdiction,
        module_entry,
        capabilities,
        schema_ownership,
        migration_ownership,
        resources,
        tests,
        source_refs,
        compatibility,
        config_rows,
    })
}

/// Stable content hash of a manifest — canonical JSON (sorted keys,
/// recursive null-drop) + SHA-256, so re-registration of byte-different
/// but semantically equal JSON still matches while any semantic drift
/// conflicts.
pub fn manifest_hash(manifest: &Value) -> String {
    crate::finance::commands::digest::sha256_hex(&crate::finance::commands::digest::canonical_json(
        manifest,
    ))
}

/// Whether the running contract version is inside the manifest's
/// declared compatibility range.
pub fn compat_covers(m: &ExtensionManifest, contract_version: u32) -> bool {
    m.compatibility.min_contract_version <= contract_version
        && contract_version <= m.compatibility.max_contract_version
}
