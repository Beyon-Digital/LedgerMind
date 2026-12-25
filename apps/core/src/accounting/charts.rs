//! Starter charts of accounts, as data (spec
//! `suite-payments-onboarding-workbench`, requirements 3.1, 3.2 and 3.5).
//!
//! One JSON file per chart under `charts/`. `generic.json` is the chart every
//! workspace has always started with. A country file names the chart it
//! `extends` and lists only what it adds, so a country chart is a superset of
//! the generic one by construction: every existing number keeps its name and
//! type. A workspace whose country has no file gets the generic chart.
//!
//! Adding a country is a new file and one line in [`FILES`]; the seeding code
//! does not change.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::Deserialize;

use super::types::AccountType;

/// The bundled chart files, by chart key.
const FILES: &[(&str, &str)] = &[
    ("generic", include_str!("charts/generic.json")),
    ("in", include_str!("charts/in.json")),
];

/// The chart a workspace gets when its country has none of its own.
pub const GENERIC: &str = "generic";

/// One account of a starter chart.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StarterAccount {
    pub number: String,
    pub name: String,
    /// The stored account type token (`ASSET`, `LIABILITY`, ...).
    #[serde(rename = "type")]
    pub kind: String,
    /// Business types that get this account; empty means every business.
    #[serde(default)]
    pub business_types: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ChartFile {
    chart: String,
    #[serde(default)]
    country: Option<String>,
    #[serde(default)]
    extends: Option<String>,
    accounts: Vec<StarterAccount>,
}

/// A chart with its inherited accounts folded in, ordered by number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StarterChart {
    pub key: String,
    /// The two-letter country this chart is for; `None` for the generic chart.
    pub country: Option<String>,
    pub accounts: Vec<StarterAccount>,
}

fn load() -> Result<Vec<StarterChart>, String> {
    let mut files: BTreeMap<String, ChartFile> = BTreeMap::new();
    for (key, text) in FILES {
        let file: ChartFile =
            serde_json::from_str(text).map_err(|e| format!("chart {key}: {e}"))?;
        if file.chart != *key {
            return Err(format!("chart {key}: file names itself {}", file.chart));
        }
        files.insert((*key).to_string(), file);
    }
    let mut charts = Vec::new();
    for (key, file) in &files {
        let mut accounts: BTreeMap<String, StarterAccount> = BTreeMap::new();
        // Parents first, so a country file can only add, never redefine.
        let mut chain = vec![file];
        let mut cursor = file;
        while let Some(parent) = &cursor.extends {
            cursor = files
                .get(parent)
                .ok_or_else(|| format!("chart {key}: extends unknown chart {parent}"))?;
            if chain.iter().any(|seen| seen.chart == cursor.chart) {
                return Err(format!("chart {key}: extends itself"));
            }
            chain.push(cursor);
        }
        for source in chain.iter().rev() {
            for account in &source.accounts {
                if AccountType::parse(&account.kind).is_none() {
                    return Err(format!(
                        "chart {}: account {} has unknown type {}",
                        source.chart, account.number, account.kind
                    ));
                }
                if account.number.trim().is_empty() || account.name.trim().is_empty() {
                    return Err(format!("chart {}: an account is blank", source.chart));
                }
                if accounts
                    .insert(account.number.clone(), account.clone())
                    .is_some()
                {
                    return Err(format!(
                        "chart {}: account {} is defined twice",
                        source.chart, account.number
                    ));
                }
            }
        }
        charts.push(StarterChart {
            key: key.clone(),
            country: file.country.clone(),
            accounts: accounts.into_values().collect(),
        });
    }
    Ok(charts)
}

/// Every bundled chart. The files are compiled in, so a malformed one is a
/// build defect: the unit tests load them, and this panics rather than seed a
/// workspace with a partial chart.
pub fn charts() -> &'static [StarterChart] {
    static CHARTS: OnceLock<Vec<StarterChart>> = OnceLock::new();
    CHARTS.get_or_init(|| load().expect("bundled starter charts are valid"))
}

/// The chart for a country: its own when one is bundled, else the generic one.
pub fn chart_for(country: &str) -> &'static StarterChart {
    let country = country.trim().to_ascii_uppercase();
    let all = charts();
    all.iter()
        .find(|c| c.country.as_deref() == Some(country.as_str()))
        .or_else(|| all.iter().find(|c| c.key == GENERIC))
        .expect("the generic chart is bundled")
}

/// The accounts a workspace of this country and business type starts with,
/// ordered by number.
pub fn starter_accounts(country: &str, business_type: &str) -> Vec<&'static StarterAccount> {
    chart_for(country)
        .accounts
        .iter()
        .filter(|a| {
            a.business_types.is_empty() || a.business_types.iter().any(|b| b == business_type)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn bundled_charts_load() {
        assert!(load().is_ok(), "{:?}", load().err());
        assert_eq!(chart_for("IN").key, "in");
        assert_eq!(chart_for("in").key, "in");
        assert_eq!(chart_for("US").key, GENERIC);
        assert_eq!(chart_for("").key, GENERIC);
    }

    #[test]
    fn india_adds_exactly_its_own_file() {
        let generic: BTreeSet<&str> = chart_for("ZZ")
            .accounts
            .iter()
            .map(|a| a.number.as_str())
            .collect();
        let added: Vec<&str> = chart_for("IN")
            .accounts
            .iter()
            .map(|a| a.number.as_str())
            .filter(|n| !generic.contains(n))
            .collect();
        assert_eq!(
            added,
            vec![
                "1010", "1160", "1500", "1600", "1700", "1710", "1990", "2400", "2410", "2500",
                "2600", "3100", "3900", "4200", "4300", "4400", "6200", "6300", "6400", "6500",
                "6600", "6700", "6800", "6900", "6950",
            ]
        );
    }
}
