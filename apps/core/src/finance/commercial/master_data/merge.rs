//! Party merge (roadmap Phase 4, spec party-item-data requirements 3.4 to 3.6).
//!
//! `merge` folds a source party into a target in one transaction:
//! * the source id becomes an alias of the target (`party_aliases`, append-only),
//!   so a stale id still resolves and party-scoped reads include the source's
//!   history;
//! * the source is set inactive and keeps its row, roles history, beneficiaries
//!   and every document, open item and journal line that names it. Nothing posted
//!   is rewritten;
//! * what the target lacks is copied from the source and nothing the target
//!   already has is overwritten: live roles, contact channels, addresses, tax
//!   identities (by jurisdiction and type) and empty commercial fields.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::digest;
use super::error::MasterDataError;
use super::parties;
use super::rowutil;
use super::types::{PartyMergeSpec, PartyStatus};
use crate::finance::commands::uow::Invocation;

/// What a merge moved, for the receipt and the person.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MergeReport {
    pub roles_copied: i64,
    pub channels_copied: i64,
    pub addresses_copied: i64,
    pub tax_identities_copied: i64,
    /// Same jurisdiction and type, different value: the target's value was kept.
    pub tax_identities_conflicting: i64,
}

async fn is_alias(tx: &DatabaseTransaction, party_id: Uuid) -> Result<bool, MasterDataError> {
    Ok(tx
        .query_one(rowutil::stmt(
            "SELECT 1 AS x FROM party_aliases WHERE alias_party_id = $1::uuid",
            vec![party_id.to_string().into()],
        ))
        .await?
        .is_some())
}

pub async fn merge(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    spec: &PartyMergeSpec,
) -> Result<MergeReport, MasterDataError> {
    if spec.source_party_id == spec.target_party_id {
        return Err(MasterDataError::forbidden("merge_same_party"));
    }
    // Lock both rows in id order so two merges over the same pair cannot deadlock.
    let (first, second) = if spec.source_party_id < spec.target_party_id {
        (spec.source_party_id, spec.target_party_id)
    } else {
        (spec.target_party_id, spec.source_party_id)
    };
    let a = parties::get_for_update(tx, first)
        .await?
        .ok_or_else(|| MasterDataError::not_found("parties", first))?;
    let b = parties::get_for_update(tx, second)
        .await?
        .ok_or_else(|| MasterDataError::not_found("parties", second))?;
    let (source, target) = if first == spec.source_party_id {
        (a, b)
    } else {
        (b, a)
    };
    let entity = inv.context.entity_id();
    if source.entity_id != entity {
        return Err(MasterDataError::not_found("parties", source.party_id));
    }
    if target.entity_id != entity {
        return Err(MasterDataError::not_found("parties", target.party_id));
    }
    if source.row_version != spec.expected_source_version {
        return Err(MasterDataError::version_conflict(
            "parties",
            source.party_id,
        ));
    }
    if target.row_version != spec.expected_target_version {
        return Err(MasterDataError::version_conflict(
            "parties",
            target.party_id,
        ));
    }
    if is_alias(tx, source.party_id).await? || is_alias(tx, target.party_id).await? {
        return Err(MasterDataError::forbidden("merge_already_merged"));
    }
    if target.status != PartyStatus::Active {
        return Err(MasterDataError::forbidden("merge_target_inactive"));
    }

    let (s, t) = (source.party_id.to_string(), target.party_id.to_string());
    let mut report = MergeReport::default();

    // Roles: open on the target any live source role it lacks.
    for role in parties::live_roles(tx, source.party_id).await? {
        let row = tx
            .query_one(rowutil::stmt(
                "INSERT INTO party_roles (party_role_id, entity_id, party_id, role, opened_command_id) \
                 SELECT $1::uuid, $2::uuid, $3::uuid, $4, $5::uuid \
                 WHERE NOT EXISTS (SELECT 1 FROM party_roles \
                                   WHERE party_id = $3::uuid AND role = $4 AND closed_at IS NULL) \
                 RETURNING party_role_id::text",
                vec![
                    digest::role_identity(&target.party_id, role.role.as_str(), &inv.command_id)
                        .to_string()
                        .into(),
                    entity.to_string().into(),
                    t.clone().into(),
                    role.role.as_str().into(),
                    inv.command_id.to_string().into(),
                ],
            ))
            .await?;
        if row.is_some() {
            report.roles_copied += 1;
        }
    }

    // Channels the target lacks (same kind and value, case-insensitive).
    let channels = tx
        .query_all(rowutil::stmt(
            "SELECT contact_channel_id::text AS id, channel, channel_value FROM party_contact_channels \
             WHERE party_id = $1::uuid ORDER BY created_at, contact_channel_id",
            vec![s.clone().into()],
        ))
        .await?;
    for ch in &channels {
        let id = rowutil::req_uuid(rowutil::opt_str(ch, "id")?, "id")?;
        let res = tx
            .execute(rowutil::stmt(
                "INSERT INTO party_contact_channels (contact_channel_id, entity_id, party_id, \
                 channel, channel_value, is_primary, verified) \
                 SELECT $1::uuid, $2::uuid, $3::uuid, $4, $5, FALSE, FALSE \
                 WHERE NOT EXISTS (SELECT 1 FROM party_contact_channels \
                                   WHERE party_id = $3::uuid AND channel = $4 \
                                     AND lower(channel_value) = lower($5)) \
                 ON CONFLICT (contact_channel_id) DO NOTHING",
                vec![
                    digest::merged_row_identity(&target.party_id, "channel", &id)
                        .to_string()
                        .into(),
                    entity.to_string().into(),
                    t.clone().into(),
                    rowutil::req_str(ch, "channel")?.into(),
                    rowutil::req_str(ch, "channel_value")?.into(),
                ],
            ))
            .await?;
        report.channels_copied += res.rows_affected() as i64;
    }

    // Addresses the target lacks (same kind, street, postal code and country).
    let addresses = tx
        .query_all(rowutil::stmt(
            "SELECT address_id::text AS id, address_kind, line1, line2, city, region, \
                    postal_code, country_code \
             FROM party_addresses WHERE party_id = $1::uuid ORDER BY created_at, address_id",
            vec![s.clone().into()],
        ))
        .await?;
    for a in &addresses {
        let id = rowutil::req_uuid(rowutil::opt_str(a, "id")?, "id")?;
        let res = tx
            .execute(rowutil::stmt(
                "INSERT INTO party_addresses (address_id, entity_id, party_id, address_kind, \
                 line1, line2, city, region, postal_code, country_code, is_primary) \
                 SELECT $1::uuid, $2::uuid, $3::uuid, $4, $5, $6, $7, $8, $9, $10, FALSE \
                 WHERE NOT EXISTS (SELECT 1 FROM party_addresses \
                                   WHERE party_id = $3::uuid AND address_kind = $4 \
                                     AND lower(line1) = lower($5) \
                                     AND COALESCE(postal_code, '') = COALESCE($9, '') \
                                     AND country_code = $10) \
                 ON CONFLICT (address_id) DO NOTHING",
                vec![
                    digest::merged_row_identity(&target.party_id, "address", &id)
                        .to_string()
                        .into(),
                    entity.to_string().into(),
                    t.clone().into(),
                    rowutil::req_str(a, "address_kind")?.into(),
                    rowutil::req_str(a, "line1")?.into(),
                    rowutil::opt_str(a, "line2")?.into(),
                    rowutil::opt_str(a, "city")?.into(),
                    rowutil::opt_str(a, "region")?.into(),
                    rowutil::opt_str(a, "postal_code")?.into(),
                    rowutil::req_str(a, "country_code")?.into(),
                ],
            ))
            .await?;
        report.addresses_copied += res.rows_affected() as i64;
    }

    // Tax identities by (jurisdiction, type); the target's own value always wins.
    let identities = tx
        .query_all(rowutil::stmt(
            "SELECT jurisdiction, identity_type, identity_value, valid_from::text AS valid_from, \
                    valid_to::text AS valid_to \
             FROM party_tax_identities WHERE party_id = $1::uuid \
             ORDER BY jurisdiction, identity_type",
            vec![s.clone().into()],
        ))
        .await?;
    for i in &identities {
        let jurisdiction = rowutil::req_str(i, "jurisdiction")?;
        let identity_type = rowutil::req_str(i, "identity_type")?;
        let value = rowutil::req_str(i, "identity_value")?;
        let existing = tx
            .query_one(rowutil::stmt(
                "SELECT identity_value FROM party_tax_identities \
                 WHERE party_id = $1::uuid AND jurisdiction = $2 AND identity_type = $3",
                vec![
                    t.clone().into(),
                    jurisdiction.clone().into(),
                    identity_type.clone().into(),
                ],
            ))
            .await?;
        match existing {
            Some(row) => {
                if rowutil::req_str(&row, "identity_value")? != value {
                    report.tax_identities_conflicting += 1;
                }
            }
            None => {
                tx.execute(rowutil::stmt(
                    "INSERT INTO party_tax_identities (tax_identity_id, entity_id, party_id, \
                     jurisdiction, identity_type, identity_value, valid_from, valid_to) \
                     VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5, $6, $7::date, $8::date)",
                    vec![
                        digest::tax_identity_id(&target.party_id, &jurisdiction, &identity_type)
                            .to_string()
                            .into(),
                        entity.to_string().into(),
                        t.clone().into(),
                        jurisdiction.into(),
                        identity_type.into(),
                        value.into(),
                        rowutil::opt_str(i, "valid_from")?.into(),
                        rowutil::opt_str(i, "valid_to")?.into(),
                    ],
                ))
                .await?;
                report.tax_identities_copied += 1;
            }
        }
    }

    // The target keeps its own commercial fields and gains the source's where empty.
    tx.execute(rowutil::stmt(
        "UPDATE parties t SET \
            default_payment_terms_id = COALESCE(t.default_payment_terms_id, s.default_payment_terms_id), \
            credit_limit = COALESCE(t.credit_limit, s.credit_limit), \
            default_currency = COALESCE(t.default_currency, s.default_currency), \
            tax_treatment = COALESCE(t.tax_treatment, s.tax_treatment), \
            updated_at = NOW(), row_version = t.row_version + 1 \
         FROM parties s WHERE t.party_id = $1::uuid AND s.party_id = $2::uuid",
        vec![t.clone().into(), s.clone().into()],
    ))
    .await?;

    // The source is history: inactive, annotated, never deleted.
    tx.execute(rowutil::stmt(
        "UPDATE parties SET status = 'INACTIVE', \
            notes = CASE WHEN notes = '' THEN $2 ELSE notes || E'\\n' || $2 END, \
            updated_at = NOW(), row_version = row_version + 1 \
         WHERE party_id = $1::uuid",
        vec![
            s.clone().into(),
            format!("Merged into {}.", target.display_name).into(),
        ],
    ))
    .await?;

    tx.execute(rowutil::stmt(
        "INSERT INTO party_aliases (alias_party_id, target_party_id, entity_id, \
         merged_command_id, merged_by_kind, merged_by_id) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5, $6::uuid)",
        vec![
            s.into(),
            t.into(),
            entity.to_string().into(),
            inv.command_id.to_string().into(),
            inv.context.principal().kind_str().to_string().into(),
            inv.context.principal().id().to_string().into(),
        ],
    ))
    .await?;
    Ok(report)
}
