//! The bundled statutory figures and a person's word that they are right.
//!
//! They come from official pages, each row with its source, but nobody at the
//! company has checked them: until somebody who manages payroll reviews them
//! (`payroll.rules.review`) nothing is installed and no run can be computed.
//! Reviewing installs them through the extension registry's own gates with that
//! person as the reviewer, so a run stays pinned to the version it used.

use std::sync::OnceLock;

use chrono::NaiveDate;
use sea_orm::DatabaseTransaction;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::rules::{overlap, Dated, Rule};
use super::{access, done, today};
use crate::db::DbRegistry;
use crate::finance::authorization::{capability as cap, ResolvedExecutionContext};
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::{self, Execution};
use crate::finance::documents_out::envelope;
use crate::finance::extensions::install;
use crate::finance::extensions::types::ConfigRow;
use crate::render::format_utc_isoformat;

pub const OP_REVIEW: &str = "payroll.rules.review";
/// `payroll.<family>.<jurisdiction>`: the prefix keeps tax from reading it.
pub const PACK_ID: &str = "payroll.in-statutory.in";
const JURISDICTION: &str = "IN";

const BUNDLED: &str = include_str!("packs/in-statutory.json");

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    key: String,
    effective_from: NaiveDate,
    #[serde(default)]
    effective_to: Option<NaiveDate>,
    /// The official pages the figures were read from.
    source: String,
    #[serde(default)]
    note: Option<String>,
    payload: Value,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Bundle {
    version: String,
    accessed_on: NaiveDate,
    rows: Vec<Row>,
}

/// The bundle and its rules, or why it cannot be used.
fn parse(text: &str) -> Result<(Bundle, Vec<Dated>), String> {
    let bundle: Bundle = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let mut rules = Vec::with_capacity(bundle.rows.len());
    for row in &bundle.rows {
        if row.source.trim().is_empty() {
            return Err(format!("{}: no source", row.key));
        }
        if row.effective_to.is_some_and(|to| to <= row.effective_from) {
            return Err(format!("{}: ends before it starts", row.key));
        }
        rules.push(Dated {
            key: row.key.clone(),
            from: row.effective_from,
            until: row.effective_to,
            rule: Rule::parse(&row.key, &row.payload)?,
        });
    }
    match overlap(&rules) {
        Some(key) => Err(format!("{key}: two rows on one day")),
        None => Ok((bundle, rules)),
    }
}

fn bundled() -> Result<&'static (Bundle, Vec<Dated>), CommandError> {
    static PARSED: OnceLock<Result<(Bundle, Vec<Dated>), String>> = OnceLock::new();
    PARSED
        .get_or_init(|| parse(BUNDLED))
        .as_ref()
        .map_err(|why| CommandError::dependency(format!("payroll_rules_invalid:{why}")))
}

/// The bundle as the registry takes it. A source is cut to what a row holds;
/// the read shows it whole.
fn manifest(bundle: &Bundle) -> Value {
    let rows: Vec<Value> = bundle
        .rows
        .iter()
        .map(|row| {
            json!({
                "row_key": row.key,
                "row_kind": if row.key.starts_with("due.") { "RETURN_FORM" } else { "TAX_RATE" },
                "jurisdiction": JURISDICTION,
                "effective_from": row.effective_from.to_string(),
                "effective_to": row.effective_to.map(|d| d.to_string()),
                "payload": row.payload,
                "source_ref": format!("bundled:payroll/in-statutory.json@{}#{}",
                                      bundle.version, row.key),
                "reviewed_version": null,
            })
        })
        .collect();
    json!({
        "manifest_version": 1,
        "pack_id": PACK_ID,
        "kind": "COUNTRY_PACK",
        "version": bundle.version,
        "display_name": "Payroll figures for India",
        "jurisdiction": JURISDICTION,
        "capabilities": [{
            "key": "payroll.calculate.in-statutory.in",
            "level": "CALCULATION_SUPPORT",
            "effect_types": [],
            "required_scopes": ["ledger:read"],
            "input_schema": {},
            "output_schema": {},
            "accounting_adapters": [],
        }],
        "schema_ownership": [],
        "migration_ownership": [],
        "resources": {"max_rows_per_read": 500, "max_payload_bytes": 65536, "max_eval_ms": 1000},
        "tests": [],
        "provenance": {"source_refs": [{
            "label": "Bundled payroll figures",
            "uri": format!("bundled:payroll/in-statutory.json@{}", bundle.version),
            "accessed_on": bundle.accessed_on.to_string(),
        }]},
        "compatibility": {"min_contract_version": 1, "max_contract_version": 1},
        "config_rows": rows,
    })
}

/// A version of the figures a run was, or is, computed with.
#[derive(Debug, Clone)]
pub struct Reviewed {
    pub version: String,
    pub rules: Vec<Dated>,
}

fn stored(version: String, rows: &[ConfigRow]) -> Result<Reviewed, CommandError> {
    let rules = rows
        .iter()
        .filter(|row| row.reviewed_by.is_some())
        .map(|row| {
            Ok(Dated {
                key: row.row_key.clone(),
                from: row.effective_from,
                until: row.effective_to,
                rule: Rule::parse(&row.row_key, &row.payload).map_err(|why| {
                    CommandError::dependency(format!("payroll_rule_stored:{why}"))
                })?,
            })
        })
        .collect::<Result<Vec<_>, CommandError>>()?;
    if overlap(&rules).is_some() {
        return Err(CommandError::dependency("payroll_rules_overlap"));
    }
    Ok(Reviewed { version, rules })
}

/// The figures a person has reviewed, if any.
pub(super) async fn in_use(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
) -> Result<Option<Reviewed>, CommandError> {
    install::active_packs_with_rows_tx(tx, entity_id, PACK_ID)
        .await?
        .into_iter()
        .find(|(pack, _)| pack.pack_id == PACK_ID)
        .map(|(pack, rows)| stored(pack.pack_version, &rows))
        .transpose()
}

/// The version a run is pinned to, whatever has replaced it since.
pub(super) async fn pinned(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    version: &str,
) -> Result<Reviewed, CommandError> {
    let (pack, rows) = install::pack_version_with_rows_tx(tx, entity_id, PACK_ID, version)
        .await?
        .ok_or_else(|| CommandError::dependency("payroll_rules_missing"))?;
    stored(pack.pack_version, &rows)
}

/// `payroll.rules.review` — a person says they have checked these figures, and
/// they come into use.
pub async fn review(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    version: &str,
) -> Result<Execution, CommandError> {
    access::require(ctx, cap::PAYROLL_MANAGE)?;
    let (bundle, _) = bundled()?;
    if version != bundle.version {
        return Err(CommandError::version_conflict("payroll_rules", version));
    }
    let payload = json!({ "version": version });
    let env = envelope(ctx, OP_REVIEW, idempotency_key, payload, None);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            let reviewer = format!("user:{}", inv.context.principal().id());
            let day = today(tx, entity_id).await?;
            install::install_reviewed_pack_tx(tx, entity_id, &manifest(bundle), &reviewer, day)
                .await?;
            // Installing leaves a suspended version suspended: say so.
            let used = in_use(tx, entity_id).await?.map(|r| r.version);
            if used.as_ref() != Some(&bundle.version) {
                return Err(CommandError::forbidden("payroll_rules_suspended"));
            }
            Ok(done(
                "extension_packs",
                "PAYROLL_RULES",
                entity_id,
                json!({"version": bundle.version}),
            ))
        })
    })
    .await
}

/// `payroll/rules` — every figure with its source, for a person to check.
pub(super) async fn show(tx: &DatabaseTransaction, entity_id: Uuid) -> Result<Value, CommandError> {
    let (bundle, _) = bundled()?;
    let active = install::active_packs_with_rows_tx(tx, entity_id, PACK_ID)
        .await?
        .into_iter()
        .find(|(pack, _)| pack.pack_id == PACK_ID);
    let reviewed = active.as_ref().and_then(|(pack, rows)| {
        let row = rows.first()?;
        Some(
            json!({"version": pack.pack_version, "reviewed_by": row.reviewed_by,
                    "reviewed_at": row.reviewed_at.map(format_utc_isoformat)}),
        )
    });
    let rows: Vec<Value> = bundle
        .rows
        .iter()
        .map(|row| {
            json!({"key": row.key, "effective_from": row.effective_from,
                   "effective_to": row.effective_to, "source": row.source, "note": row.note,
                   "figures": row.payload})
        })
        .collect();
    Ok(
        json!({"version": bundle.version, "accessed_on": bundle.accessed_on,
              // Read from official pages, not confirmed by an adviser.
              "approximate": true, "reviewed": reviewed, "rows": rows}),
    )
}

#[cfg(test)]
pub(super) fn bundled_rules() -> Vec<Dated> {
    parse(BUNDLED).expect("the bundled figures").1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::finance::extensions::manifest::parse_manifest;
    use crate::finance::payroll::rules::on;

    #[test]
    fn the_bundled_figures_are_whole_and_the_registry_takes_them() {
        let (bundle, rules) = parse(BUNDLED).unwrap();
        let parsed = parse_manifest(&manifest(&bundle)).unwrap();
        assert_eq!(parsed.pack_id, PACK_ID);
        assert_eq!(parsed.config_rows.len(), rules.len());
        // Off until a person reviews them.
        assert!(parsed
            .config_rows
            .iter()
            .all(|r| r.reviewed_version.is_none()));
        for row in &bundle.rows {
            assert!(
                row.source.contains(".gov.in"),
                "{} names an official page",
                row.key
            );
        }
        let now = on(&rules, bundle.accessed_on);
        assert!(now.pf.is_some() && now.esi.is_some());
        assert_eq!(now.salary.iter().filter(|s| s.default).count(), 1);
        assert_eq!(now.salary.len(), 2);
        assert_eq!(now.pt.keys().copied().collect::<Vec<_>>(), ["KA", "MH"]);
        assert_eq!(
            now.due.keys().copied().collect::<Vec<_>>(),
            ["ESI", "PF", "TDS"]
        );
    }

    /// Requirement 1.4: one thing wrong and nothing of it is used.
    #[test]
    fn a_bundle_with_one_fault_is_refused() {
        for (right, wrong) in [
            ("\"0.12\"", "0.12"),
            ("\"0.12\"", "\"1.2\""),
            ("\"NEAREST_RUPEE\"", "\"DOWN\""),
            ("\"key\": \"esi\"", "\"key\": \"esic\""),
            ("\"above\": \"400000\"", "\"above\": \"900000\""),
            (
                "\"effective_to\": \"2027-04-01\"",
                "\"effective_to\": \"2026-04-01\"",
            ),
            ("\"key\": \"due.esi\"", "\"key\": \"due.pf\""),
            ("\"annual_cap\"", "\"yearly_cap\""),
        ] {
            assert!(BUNDLED.contains(right), "{right}");
            assert!(
                parse(&BUNDLED.replacen(right, wrong, 1)).is_err(),
                "{wrong}"
            );
        }
    }
}
