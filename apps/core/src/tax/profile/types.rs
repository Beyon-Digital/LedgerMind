use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::finance::commands::{digest, CommandError};
use crate::tax::{TaxCode, TaxCodeSpec, TaxComputation};

pub const CALCULATOR_VERSION: &str = "decimal-tax-v1";
pub const CUSTOM_PLUGIN_ID: &str = "custom-rules";
pub const CUSTOM_PLUGIN_VERSION: &str = "1";
pub const MAX_CUSTOM_CODES: usize = 64;

/// A taxpayer profile. This does not grant any application permissions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EntityKind {
    Personal,
    SoleProprietor,
    Company,
    Partnership,
    Nonprofit,
}

impl EntityKind {
    pub const ALL: [Self; 5] = [
        Self::Personal,
        Self::SoleProprietor,
        Self::Company,
        Self::Partnership,
        Self::Nonprofit,
    ];
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveTaxProfile {
    pub country: String,
    pub entity_kind: EntityKind,
    pub period_start: String,
    pub period_end: String,
    /// A subdivision may be needed, e.g. US-CA. Defaults to country.
    #[serde(default)]
    pub jurisdiction: Option<String>,
    /// No plugin is a valid incomplete setup, with no calculation available.
    #[serde(default)]
    pub plugin_id: Option<String>,
    #[serde(default)]
    pub plugin_version: Option<String>,
    pub expected_version: i32,
    /// Evidence supplied by the owner. A reference is not a legal review.
    #[serde(default)]
    pub source_refs: Vec<String>,
    /// Data-only percentage/component rules for the custom-rules plugin.
    /// No executable module, arbitrary expression, or SQL can be supplied.
    #[serde(default)]
    pub custom_codes: Vec<TaxCodeSpec>,
    /// Filing identity of the business under a bundled or runtime plugin
    /// (GSTIN, VAT ID…), recorded on the registration that saving enables.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registration_number: Option<String>,
    /// Optional role → account number overrides for the registration's
    /// accounts; unmapped roles use the pack's suggested accounts.
    #[serde(default, skip_serializing_if = "std::collections::HashMap::is_empty")]
    pub account_map: std::collections::HashMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaxProfileSnapshot {
    pub country: String,
    pub entity_kind: EntityKind,
    pub period_start: String,
    pub period_end: String,
    pub jurisdiction: String,
    pub plugin_id: Option<String>,
    pub plugin_version: Option<String>,
    pub calculator_version: String,
    pub status: String,
    pub readiness: String,
    pub source_refs: Vec<String>,
    pub codes: Vec<TaxCode>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaxProfile {
    pub entity_id: String,
    pub version: i32,
    #[serde(flatten)]
    pub snapshot: TaxProfileSnapshot,
    pub snapshot_digest: String,
    pub created_at: String,
    pub created_by: String,
}

#[derive(Debug, Serialize)]
pub struct TaxPreview {
    pub entity_id: String,
    pub profile_version: i32,
    pub snapshot_digest: String,
    pub plugin_id: Option<String>,
    pub plugin_version: Option<String>,
    pub calculator_version: String,
    pub document_date: String,
    pub status: &'static str,
    pub requires_review: bool,
    pub source_refs: Vec<String>,
    pub calculation: TaxComputation,
}

pub fn invalid(field: &str, reason: &str) -> CommandError {
    CommandError::new(
        "INVALID_REQUEST",
        format!("{field}:{reason}"),
        "correct the profile fields and retry",
    )
}

pub fn date(field: &str, value: &str) -> Result<NaiveDate, CommandError> {
    let parsed = NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .map_err(|_| invalid(field, "expected a valid YYYY-MM-DD date"))?;
    if parsed.format("%Y-%m-%d").to_string() != value {
        return Err(invalid(field, "expected a valid YYYY-MM-DD date"));
    }
    Ok(parsed)
}

pub fn country(value: &str) -> Result<String, CommandError> {
    let value = value.trim().to_ascii_uppercase();
    if value.len() != 2 || !value.bytes().all(|b| b.is_ascii_uppercase()) {
        return Err(invalid("country", "expected a two-letter country code"));
    }
    Ok(value)
}

pub fn snapshot_digest(snapshot: &TaxProfileSnapshot) -> Result<String, CommandError> {
    let value = serde_json::to_value(snapshot)
        .map_err(|_| CommandError::dependency("tax_profile_serialization"))?;
    Ok(digest::sha256(digest::canonical_json(&value).as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// Calendar/period checks are explicit; no tax year is guessed from a locale.
pub fn validate_period(start: &str, end: &str) -> Result<(), CommandError> {
    if date("period_start", start)? > date("period_end", end)? {
        return Err(invalid("period_end", "must be on or after period_start"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_kind_cannot_be_an_access_role() {
        assert!(serde_json::from_str::<EntityKind>("\"COMPANY_OWNER\"").is_err());
        assert_eq!(
            serde_json::from_str::<EntityKind>("\"PERSONAL\"").unwrap(),
            EntityKind::Personal
        );
    }

    #[test]
    fn calendar_dates_and_periods_are_checked() {
        assert!(date("date", "2026-02-30").is_err());
        assert!(date("date", "2026-2-01").is_err());
        assert!(date("date", "2024-02-29").is_ok());
        assert!(validate_period("2026-12-31", "2026-01-01").is_err());
        assert!(validate_period("2026-01-01", "2026-12-31").is_ok());
    }

    #[test]
    fn country_normalization_does_not_infer_a_country() {
        assert_eq!(country(" in ").unwrap(), "IN");
        assert!(country("").is_err());
        assert!(country("India").is_err());
    }
}
