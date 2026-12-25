//! What withholding needs to know about a party (`india-tax-depth`
//! requirement 7.5), the workspace's withholding registration, and the reads
//! over both.
//!
//! A profile is saved whole over the revision the person saw. The PAN itself
//! is not part of it: it is the party's own tax identity, or the one inside its
//! GSTIN.

use std::collections::HashMap;

use sea_orm::{ConnectionTrait, DatabaseTransaction, DbBackend, Statement, Value};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::db::DbRegistry;
use crate::finance::authorization::{capability, ResolvedExecutionContext};
use crate::finance::commands::digest::effect_identity;
use crate::finance::commands::uow::{self, Invocation};
use crate::finance::commands::{CommandError, Execution};
use crate::finance::commercial::master_data::validate::{
    check_identity, gstin_parts, normalize_identity_value,
};
use crate::tax::commands::{envelope, recorded, require_write_scope};
use crate::tax::pack::{PackDescriptor, PackType};
use crate::tax::store;

use super::{amount, percent, Certificate, DeducteeKind, INDIA_FAMILY};

pub const SAVE_PROFILE_OPERATION: &str = "tax.withholding.party_profile.save";

/// The most certificates one party keeps on its current revision.
const CERTIFICATES_MAX: usize = 50;

fn stmt(sql: &str, values: Vec<Value>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Postgres, sql, values)
}

/// The workspace's active withholding registration with the pack version it is
/// pinned to.
#[derive(Debug, Clone)]
pub struct Registration {
    pub id: Uuid,
    pub pack: PackDescriptor,
    /// Role to account number, as chosen when it was enabled.
    accounts: HashMap<String, String>,
}

impl Registration {
    /// The account a role posts to.
    pub fn account(&self, role: &str) -> Option<String> {
        self.accounts
            .get(role)
            .cloned()
            .or_else(|| self.pack.role(role).map(|r| r.suggested_number.clone()))
    }
}

/// The active India withholding registration, or `None` when the workspace has
/// not enabled one.
pub async fn registration(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
) -> Result<Option<Registration>, CommandError> {
    let Some(row) = tx
        .query_one(stmt(
            "SELECT id::text AS id, pack_version, jurisdiction, account_map::text AS account_map \
             FROM tenant_tax_registrations WHERE pack_id = $1 AND is_active \
             ORDER BY jurisdiction LIMIT 1",
            vec![INDIA_FAMILY.into()],
        ))
        .await
        .map_err(CommandError::storage)?
    else {
        return Ok(None);
    };
    let text = |col: &str| {
        row.try_get::<String>("", col)
            .map_err(CommandError::storage)
    };
    let pack = store::load_pinned_tx(
        tx,
        Some(*entity_id),
        INDIA_FAMILY,
        &text("jurisdiction")?,
        &text("pack_version")?,
    )
    .await?
    .filter(|p| p.pack_type == PackType::Withholding)
    .ok_or_else(|| CommandError::dependency("pinned_withholding_pack_missing"))?;
    Ok(Some(Registration {
        id: text("id")?
            .parse()
            .map_err(|_| CommandError::dependency("registration_id_decode"))?,
        pack,
        accounts: serde_json::from_str(&text("account_map")?)
            .map_err(|_| CommandError::dependency("account_map_decode"))?,
    }))
}

/// What withholding reads about a party.
#[derive(Debug, Clone, Default)]
pub struct PartyFacts {
    /// The party's valid PAN.
    pub pan: Option<String>,
    pub kind_override: Option<DeducteeKind>,
    pub default_section: Option<String>,
    pub certificates: Vec<Certificate>,
    pub revision: i32,
}

/// The party's PAN (its own identity, else the one inside its GSTIN) and its
/// current profile. A PAN that does not read as one counts as none.
pub async fn party_facts(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    party_id: &Uuid,
) -> Result<PartyFacts, CommandError> {
    let ids = || -> Vec<Value> { vec![entity_id.to_string().into(), party_id.to_string().into()] };
    let mut facts = PartyFacts::default();
    let mut from_gstin = None;
    for row in tx
        .query_all(stmt(
            "SELECT upper(identity_type) AS kind, identity_value FROM party_tax_identities \
             WHERE entity_id = $1::uuid AND party_id = $2::uuid AND jurisdiction = 'IN' \
               AND upper(identity_type) IN ('PAN', 'GSTIN')",
            ids(),
        ))
        .await
        .map_err(CommandError::storage)?
    {
        let value = row
            .try_get::<String>("", "identity_value")
            .map_err(CommandError::storage)?;
        let kind = row
            .try_get::<String>("", "kind")
            .map_err(CommandError::storage)?;
        if kind == "PAN" {
            facts.pan = check_identity("IN", "PAN", &value).ok();
        } else {
            from_gstin = gstin_parts(&normalize_identity_value(&value)).map(|(_, pan)| pan);
        }
    }
    facts.pan = facts.pan.or(from_gstin);
    let Some(row) = tx
        .query_one(stmt(
            "SELECT revision, deductee_kind_override, default_section, \
                    certificates::text AS certificates \
             FROM party_withholding_profiles \
             WHERE entity_id = $1::uuid AND party_id = $2::uuid \
             ORDER BY revision DESC LIMIT 1",
            ids(),
        ))
        .await
        .map_err(CommandError::storage)?
    else {
        return Ok(facts);
    };
    let text = |col: &str| {
        row.try_get::<Option<String>>("", col)
            .map_err(CommandError::storage)
    };
    facts.revision = row
        .try_get::<i32>("", "revision")
        .map_err(CommandError::storage)?;
    facts.kind_override = text("deductee_kind_override")?
        .as_deref()
        .and_then(DeducteeKind::parse);
    facts.default_section = text("default_section")?;
    facts.certificates = serde_json::from_str(&text("certificates")?.unwrap_or_default())
        .map_err(|_| CommandError::dependency("certificates_decode"))?;
    Ok(facts)
}

// ----------------------------------------------------------------------
// tax.withholding.party_profile.save
// ----------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SaveProfile {
    pub party_id: Uuid,
    /// The revision the person was looking at; 0 when none was saved.
    pub expected_revision: i32,
    #[serde(default)]
    pub deductee_kind_override: Option<DeducteeKind>,
    #[serde(default)]
    pub default_section: Option<String>,
    #[serde(default)]
    pub certificates: Vec<Certificate>,
}

fn is_date(s: &str) -> bool {
    chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d")
        .is_ok_and(|d| d.format("%Y-%m-%d").to_string() == s)
}

impl SaveProfile {
    /// The first thing wrong with the certificates, by position from 1.
    fn check(&self) -> Result<(), CommandError> {
        if self.certificates.len() > CERTIFICATES_MAX {
            return Err(CommandError::forbidden("too_many_certificates"));
        }
        for (i, c) in self.certificates.iter().enumerate() {
            let bad = |what: &str| {
                Err(CommandError::forbidden(format!(
                    "certificate_{what}:{}",
                    i + 1
                )))
            };
            if c.number.trim().is_empty() || c.number.len() > 40 || c.number.trim() != c.number {
                return bad("number_invalid");
            }
            if percent(&c.rate).is_none() {
                return bad("rate_invalid");
            }
            if !is_date(&c.valid_from) || !is_date(&c.valid_to) || c.valid_from > c.valid_to {
                return bad("window_invalid");
            }
            if amount(&c.amount_limit).is_none_or(|a| a.is_zero()) {
                return bad("limit_invalid");
            }
            if self.certificates[..i]
                .iter()
                .any(|o| o.number == c.number && o.section == c.section)
            {
                return bad("repeated");
            }
        }
        Ok(())
    }

    fn sections(&self) -> impl Iterator<Item = &str> {
        self.default_section
            .as_deref()
            .into_iter()
            .chain(self.certificates.iter().map(|c| c.section.as_str()))
    }
}

async fn record_profile(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    input: &SaveProfile,
) -> Result<serde_json::Value, CommandError> {
    let entity_id = inv.context.entity_id();
    let party = input.party_id.to_string();
    tx.query_one(stmt(
        "SELECT 1 AS present FROM parties \
         WHERE entity_id = $1::uuid AND party_id = $2::uuid FOR UPDATE",
        vec![entity_id.to_string().into(), party.clone().into()],
    ))
    .await
    .map_err(CommandError::storage)?
    .ok_or_else(|| CommandError::not_found("parties", &party))?;
    let registration = registration(tx, &entity_id)
        .await?
        .ok_or_else(|| CommandError::forbidden("withholding_not_enabled"))?;
    // A section is named whatever its dates: a certificate may be for last
    // year's.
    if let Some(unknown) = input.sections().find(|s| {
        !registration
            .pack
            .withholding_sections
            .iter()
            .any(|known| known.section == *s)
    }) {
        return Err(CommandError::forbidden(format!(
            "withholding_section_unknown:{unknown}"
        )));
    }
    let current = party_facts(tx, &entity_id, &input.party_id).await?.revision;
    if current != input.expected_revision {
        return Err(CommandError::version_conflict(
            "party_withholding_profiles",
            &party,
        ));
    }
    let profile_id = effect_identity(&inv.command_id, "party-withholding-profile");
    let revision = current + 1;
    let certificates = serde_json::to_string(&input.certificates)
        .map_err(|_| CommandError::dependency("certificates_serialization"))?;
    tx.execute(stmt(
        "INSERT INTO party_withholding_profiles \
         (profile_id, entity_id, party_id, revision, deductee_kind_override, \
          default_section, certificates, command_id, recorded_by_kind, recorded_by_id) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5, $6, $7::jsonb, $8::uuid, $9, $10::uuid)",
        vec![
            profile_id.to_string().into(),
            entity_id.to_string().into(),
            party.clone().into(),
            revision.into(),
            input.deductee_kind_override.map(|k| k.as_str()).into(),
            input.default_section.clone().into(),
            certificates.into(),
            inv.command_id.to_string().into(),
            inv.context.principal().kind_str().into(),
            inv.context.principal().id().to_string().into(),
        ],
    ))
    .await
    .map_err(CommandError::storage)?;
    Ok(json!({
        "party_id": party,
        "profile_id": profile_id.to_string(),
        "revision": revision,
    }))
}

/// `tax.withholding.party_profile.save`.
pub async fn save_profile(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    key: &str,
    input: SaveProfile,
) -> Result<Execution, CommandError> {
    require_write_scope(ctx)?;
    if !ctx.has_capability(capability::PARTY_WRITE) {
        return Err(CommandError::forbidden("capability:party:write"));
    }
    input.check()?;
    let payload = serde_json::to_value(&input)
        .map_err(|_| CommandError::dependency("profile_serialization"))?;
    let env = envelope(
        ctx,
        SAVE_PROFILE_OPERATION,
        key,
        input.party_id.to_string(),
        payload,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let result = record_profile(tx, &inv, &input).await?;
            Ok(recorded(
                "PARTY_WITHHOLDING_PROFILE",
                "party_withholding_profiles",
                result["profile_id"].as_str().unwrap_or_default(),
                result.clone(),
            ))
        })
    })
    .await
}

// ----------------------------------------------------------------------
// Reads
// ----------------------------------------------------------------------

/// The sections in force on a date, with whether the rates are reviewed.
pub async fn sections(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    date: &str,
) -> Result<serde_json::Value, CommandError> {
    let Some(registration) = registration(tx, entity_id).await? else {
        return Ok(json!({ "enabled": false, "sections": [] }));
    };
    let in_force: Vec<_> = registration
        .pack
        .withholding_sections
        .iter()
        .filter(|s| s.in_force_on(date))
        .collect();
    Ok(json!({
        "enabled": true,
        "registration_id": registration.id.to_string(),
        "pack_version": registration.pack.version,
        "approximate": registration.pack.approximate,
        "date": date,
        "sections": in_force,
    }))
}

/// A party's current profile, whether it has a valid PAN, and the kind of payee
/// it counts as, with where that came from.
pub async fn profile(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    party_id: &Uuid,
) -> Result<serde_json::Value, CommandError> {
    let facts = party_facts(tx, entity_id, party_id).await?;
    let from_pan = facts.pan.as_deref().map(DeducteeKind::of_pan);
    let kind = facts.kind_override.or(from_pan);
    Ok(json!({
        "party_id": party_id.to_string(),
        "revision": facts.revision,
        "has_pan": facts.pan.is_some(),
        "deductee_kind": kind,
        "deductee_kind_source": match (facts.kind_override, from_pan) {
            (Some(_), _) => Some("profile"),
            (None, Some(_)) => Some("pan"),
            (None, None) => None,
        },
        "deductee_kind_override": facts.kind_override,
        "default_section": facts.default_section,
        "certificates": facts.certificates,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn certificate() -> Certificate {
        Certificate {
            number: "AB123".into(),
            section: "S1".into(),
            rate: "0.5".into(),
            valid_from: "2026-04-01".into(),
            valid_to: "2027-03-31".into(),
            amount_limit: "100000".into(),
        }
    }

    fn save(certificates: Vec<Certificate>) -> SaveProfile {
        SaveProfile {
            party_id: Uuid::nil(),
            expected_revision: 0,
            deductee_kind_override: None,
            default_section: Some("S1".into()),
            certificates,
        }
    }

    #[test]
    fn a_certificate_is_checked_field_by_field() {
        assert!(save(vec![certificate()]).check().is_ok());
        type Break = fn(&mut Certificate);
        let cases: [(Break, &str); 6] = [
            (|c| c.number = " ".into(), "certificate_number_invalid:1"),
            (|c| c.rate = "101".into(), "certificate_rate_invalid:1"),
            (
                |c| c.valid_to = "2026-03-31".into(),
                "certificate_window_invalid:1",
            ),
            (
                |c| c.valid_from = "1/4/2026".into(),
                "certificate_window_invalid:1",
            ),
            (
                |c| c.amount_limit = "0".into(),
                "certificate_limit_invalid:1",
            ),
            (
                |c| c.amount_limit = "1.00001".into(),
                "certificate_limit_invalid:1",
            ),
        ];
        for (break_it, reason) in cases {
            let mut c = certificate();
            break_it(&mut c);
            assert_eq!(
                save(vec![c]).check().map_err(|e| e.reason().to_string()),
                Err(reason.to_string())
            );
        }
        assert_eq!(
            save(vec![certificate(), certificate()])
                .check()
                .map_err(|e| e.reason().to_string()),
            Err("certificate_repeated:2".to_string())
        );
    }
}
