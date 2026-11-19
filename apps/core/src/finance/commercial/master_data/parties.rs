//! Parties — the single counterpart anchor (§10.1). One `parties` row
//! per real counterparty; `party_roles` carries one-or-more open roles
//! (CUSTOMER/VENDOR/PAYEE) — an org is never forced into exactly one
//! role. Addresses, tax identities and contact channels hang off the
//! party and are upserted in the same command transaction.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::digest;
use super::error::MasterDataError;
use super::rowutil;
use super::types::{
    AddressInput, ChannelInput, Party, PartyKind, PartyRole, PartyRoleKind, PartyStatus,
    TaxIdentityInput, TaxTreatment,
};
use super::validate;
use crate::finance::commands::uow::Invocation;

// ---------------------------------------------------------------------------
// Reads
// ---------------------------------------------------------------------------

fn party_from_row(row: sea_orm::QueryResult) -> Result<Party, MasterDataError> {
    Ok(Party {
        party_id: rowutil::req_uuid(rowutil::opt_str(&row, "party_id")?, "party_id")?,
        entity_id: rowutil::req_uuid(rowutil::opt_str(&row, "entity_id")?, "entity_id")?,
        display_name: rowutil::req_str(&row, "display_name")?,
        party_kind: PartyKind::parse(&rowutil::req_str(&row, "party_kind")?)
            .ok_or_else(|| MasterDataError::dependency("party_kind_decode"))?,
        external_ref: rowutil::opt_str(&row, "external_ref")?,
        status: PartyStatus::parse(&rowutil::req_str(&row, "status")?)
            .ok_or_else(|| MasterDataError::dependency("party_status_decode"))?,
        notes: rowutil::req_str(&row, "notes")?,
        default_payment_terms_id: rowutil::opt_uuid(
            rowutil::opt_str(&row, "default_payment_terms_id")?,
            "default_payment_terms_id",
        )?,
        credit_limit: rowutil::opt_str(&row, "credit_limit")?,
        default_currency: rowutil::opt_str(&row, "default_currency")?,
        tax_treatment: rowutil::opt_str(&row, "tax_treatment")?
            .map(|t| {
                TaxTreatment::parse(&t)
                    .ok_or_else(|| MasterDataError::dependency("tax_treatment_decode"))
            })
            .transpose()?,
        created_command_id: rowutil::req_uuid(
            rowutil::opt_str(&row, "created_command_id")?,
            "created_command_id",
        )?,
        created_by_kind: rowutil::req_str(&row, "created_by_kind")?,
        created_by_id: rowutil::req_uuid(
            rowutil::opt_str(&row, "created_by_id")?,
            "created_by_id",
        )?,
        created_at: rowutil::ts(&row, "created_at")
            .ok_or_else(|| MasterDataError::dependency("created_at_missing"))?,
        updated_at: rowutil::ts(&row, "updated_at")
            .ok_or_else(|| MasterDataError::dependency("updated_at_missing"))?,
        row_version: rowutil::req_i64(&row, "row_version")?,
    })
}

const PARTY_SELECT: &str =
    "SELECT party_id::text, entity_id::text, display_name, party_kind, external_ref, \
     status, notes, default_payment_terms_id::text, credit_limit::text, default_currency, \
     tax_treatment, created_command_id::text, created_by_kind, created_by_id::text, \
     created_at, updated_at, row_version::text FROM parties";

/// Fetch a party by id.
pub async fn get(
    tx: &DatabaseTransaction,
    party_id: Uuid,
) -> Result<Option<Party>, MasterDataError> {
    tx.query_one(rowutil::stmt(
        &format!("{PARTY_SELECT} WHERE party_id = $1::uuid"),
        vec![party_id.to_string().into()],
    ))
    .await?
    .map(party_from_row)
    .transpose()
}

/// Fetch a party under `FOR UPDATE` — the linearization point for party
/// writes (concurrent commands on the same party serialize here).
pub async fn get_for_update(
    tx: &DatabaseTransaction,
    party_id: Uuid,
) -> Result<Option<Party>, MasterDataError> {
    tx.query_one(rowutil::stmt(
        &format!("{PARTY_SELECT} WHERE party_id = $1::uuid FOR UPDATE"),
        vec![party_id.to_string().into()],
    ))
    .await?
    .map(party_from_row)
    .transpose()
}

/// Fetch a party by (entity, external_ref) — the idempotent-create key.
pub async fn get_by_external_ref(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    external_ref: &str,
) -> Result<Option<Party>, MasterDataError> {
    tx.query_one(rowutil::stmt(
        &format!("{PARTY_SELECT} WHERE entity_id = $1::uuid AND external_ref = $2"),
        vec![entity_id.to_string().into(), external_ref.into()],
    ))
    .await?
    .map(party_from_row)
    .transpose()
}

/// Live roles for a party (closed roles are history, excluded here).
pub async fn live_roles(
    tx: &DatabaseTransaction,
    party_id: Uuid,
) -> Result<Vec<PartyRole>, MasterDataError> {
    let rows = tx
        .query_all(rowutil::stmt(
            "SELECT party_role_id::text, entity_id::text, party_id::text, role, \
             opened_command_id::text, closed_command_id::text, opened_at, closed_at \
             FROM party_roles WHERE party_id = $1::uuid AND closed_at IS NULL \
             ORDER BY role, opened_at, party_role_id",
            vec![party_id.to_string().into()],
        ))
        .await?;
    rows.iter()
        .map(|r| {
            Ok(PartyRole {
                party_role_id: rowutil::req_uuid(
                    rowutil::opt_str(r, "party_role_id")?,
                    "party_role_id",
                )?,
                entity_id: rowutil::req_uuid(rowutil::opt_str(r, "entity_id")?, "entity_id")?,
                party_id: rowutil::req_uuid(rowutil::opt_str(r, "party_id")?, "party_id")?,
                role: PartyRoleKind::parse(&rowutil::req_str(r, "role")?)
                    .ok_or_else(|| MasterDataError::dependency("role_decode"))?,
                opened_command_id: rowutil::req_uuid(
                    rowutil::opt_str(r, "opened_command_id")?,
                    "opened_command_id",
                )?,
                closed_command_id: rowutil::opt_uuid(
                    rowutil::opt_str(r, "closed_command_id")?,
                    "closed_command_id",
                )?,
                opened_at: rowutil::ts(r, "opened_at")
                    .ok_or_else(|| MasterDataError::dependency("opened_at_missing"))?,
                closed_at: rowutil::ts(r, "closed_at"),
            })
        })
        .collect()
}

/// All roles (open + closed) for history-aware consumers.
pub async fn all_roles(
    tx: &DatabaseTransaction,
    party_id: Uuid,
) -> Result<Vec<PartyRole>, MasterDataError> {
    let rows = tx
        .query_all(rowutil::stmt(
            "SELECT party_role_id::text, entity_id::text, party_id::text, role, \
             opened_command_id::text, closed_command_id::text, opened_at, closed_at \
             FROM party_roles WHERE party_id = $1::uuid \
             ORDER BY opened_at, party_role_id",
            vec![party_id.to_string().into()],
        ))
        .await?;
    rows.iter()
        .map(|r| {
            Ok(PartyRole {
                party_role_id: rowutil::req_uuid(
                    rowutil::opt_str(r, "party_role_id")?,
                    "party_role_id",
                )?,
                entity_id: rowutil::req_uuid(rowutil::opt_str(r, "entity_id")?, "entity_id")?,
                party_id: rowutil::req_uuid(rowutil::opt_str(r, "party_id")?, "party_id")?,
                role: PartyRoleKind::parse(&rowutil::req_str(r, "role")?)
                    .ok_or_else(|| MasterDataError::dependency("role_decode"))?,
                opened_command_id: rowutil::req_uuid(
                    rowutil::opt_str(r, "opened_command_id")?,
                    "opened_command_id",
                )?,
                closed_command_id: rowutil::opt_uuid(
                    rowutil::opt_str(r, "closed_command_id")?,
                    "closed_command_id",
                )?,
                opened_at: rowutil::ts(r, "opened_at")
                    .ok_or_else(|| MasterDataError::dependency("opened_at_missing"))?,
                closed_at: rowutil::ts(r, "closed_at"),
            })
        })
        .collect()
}

/// Parties sharing a normalized name in this entity — the duplicate
/// detector's input. `name` is pre-normalized by the caller (lower + trim).
pub async fn same_name_candidates(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    normalized_name: &str,
) -> Result<Vec<Party>, MasterDataError> {
    let rows = tx
        .query_all(rowutil::stmt(
            &format!(
                "{PARTY_SELECT} WHERE entity_id = $1::uuid \
                 AND lower(btrim(display_name)) = $2 \
                 ORDER BY created_at, party_id"
            ),
            vec![entity_id.to_string().into(), normalized_name.into()],
        ))
        .await?;
    rows.into_iter().map(party_from_row).collect()
}

// ---------------------------------------------------------------------------
// Writes (called inside the command handler's transaction)
// ---------------------------------------------------------------------------

fn validate_party_input(
    display_name: &str,
    external_ref: Option<&str>,
    roles: &[PartyRoleKind],
) -> Result<(), MasterDataError> {
    if display_name.trim().is_empty() || display_name.len() > 255 {
        return Err(MasterDataError::forbidden("invalid_display_name"));
    }
    if let Some(r) = external_ref {
        if r.is_empty() || r.len() > 63 {
            return Err(MasterDataError::forbidden("invalid_external_ref"));
        }
    }
    if roles.is_empty() {
        return Err(MasterDataError::forbidden("party_needs_at_least_one_role"));
    }
    Ok(())
}

/// Check the commercial fields of a create or update and return the credit
/// limit in the exact text the column stores.
fn check_commercial(
    credit_limit: Option<&str>,
    default_currency: Option<&str>,
) -> Result<Option<String>, MasterDataError> {
    let credit = credit_limit
        .map(|c| {
            validate::parse_credit_limit(c)
                .map(|d| d.to_string())
                .map_err(MasterDataError::forbidden)
        })
        .transpose()?;
    if let Some(cur) = default_currency {
        if !validate::valid_currency(cur) {
            return Err(MasterDataError::forbidden("invalid_default_currency"));
        }
    }
    Ok(credit)
}

/// A party's default terms must be a `payment_terms` row of the same entity.
async fn require_terms(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    terms_id: Option<Uuid>,
) -> Result<(), MasterDataError> {
    let Some(terms_id) = terms_id else {
        return Ok(());
    };
    let found = tx
        .query_one(rowutil::stmt(
            "SELECT 1 AS ok FROM payment_terms \
             WHERE payment_terms_id = $1::uuid AND entity_id = $2::uuid",
            vec![terms_id.to_string().into(), entity_id.to_string().into()],
        ))
        .await?;
    if found.is_none() {
        return Err(MasterDataError::not_found("payment_terms", terms_id));
    }
    Ok(())
}

async fn insert_party(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    party_id: Uuid,
    spec: &super::types::PartyCreateSpec,
) -> Result<(), MasterDataError> {
    require_terms(tx, inv.context.entity_id(), spec.default_payment_terms_id).await?;
    let credit = check_commercial(
        spec.credit_limit.as_deref(),
        spec.default_currency.as_deref(),
    )?;
    tx.execute(rowutil::stmt(
        "INSERT INTO parties (party_id, entity_id, display_name, party_kind, external_ref, \
         status, notes, default_payment_terms_id, credit_limit, default_currency, tax_treatment, \
         created_command_id, created_by_kind, created_by_id) \
         VALUES ($1::uuid, $2::uuid, $3, $4, $5, 'ACTIVE', $6, $10::uuid, $11::numeric, $12, $13, \
                 $7::uuid, $8, $9::uuid)",
        vec![
            party_id.to_string().into(),
            inv.context.entity_id().to_string().into(),
            spec.display_name.clone().into(),
            spec.party_kind.as_str().into(),
            spec.external_ref.clone().into(),
            spec.notes.clone().into(),
            inv.command_id.to_string().into(),
            inv.context.principal().kind_str().to_string().into(),
            inv.context.principal().id().to_string().into(),
            spec.default_payment_terms_id.map(|u| u.to_string()).into(),
            credit.into(),
            spec.default_currency.clone().into(),
            spec.tax_treatment.map(|t| t.as_str().to_string()).into(),
        ],
    ))
    .await?;
    Ok(())
}

async fn open_role(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    party_id: Uuid,
    role: PartyRoleKind,
) -> Result<bool, MasterDataError> {
    // ON CONFLICT on the partial live index is not supported; claim via
    // insert-if-absent — a won insert is the linearization point.
    let row = tx
        .query_one(rowutil::stmt(
            "INSERT INTO party_roles (party_role_id, entity_id, party_id, role, opened_command_id) \
             SELECT $1::uuid, $2::uuid, $3::uuid, $4, $5::uuid \
             WHERE NOT EXISTS (SELECT 1 FROM party_roles \
                               WHERE party_id = $3::uuid AND role = $4 AND closed_at IS NULL) \
             RETURNING party_role_id::text",
            vec![
                digest::role_identity(&party_id, role.as_str(), &inv.command_id)
                    .to_string()
                    .into(),
                inv.context.entity_id().to_string().into(),
                party_id.to_string().into(),
                role.as_str().into(),
                inv.command_id.to_string().into(),
            ],
        ))
        .await?;
    Ok(row.is_some())
}

async fn close_role(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    party_id: Uuid,
    role: PartyRoleKind,
) -> Result<bool, MasterDataError> {
    let res = tx
        .execute(rowutil::stmt(
            "UPDATE party_roles SET closed_at = NOW(), closed_command_id = $4::uuid \
             WHERE party_id = $1::uuid AND role = $2 AND entity_id = $3::uuid \
               AND closed_at IS NULL",
            vec![
                party_id.to_string().into(),
                role.as_str().into(),
                inv.context.entity_id().to_string().into(),
                inv.command_id.to_string().into(),
            ],
        ))
        .await?;
    Ok(res.rows_affected() > 0)
}

async fn upsert_address(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    party_id: Uuid,
    input: &AddressInput,
) -> Result<(), MasterDataError> {
    if input.address_key.trim().is_empty()
        || input.line1.trim().is_empty()
        || input.line1.len() > 255
        || input.country_code.len() != 2
        || !input.country_code.chars().all(|c| c.is_ascii_uppercase())
    {
        return Err(MasterDataError::forbidden("invalid_address_input"));
    }
    if input.is_primary {
        // One primary address per kind: demote the others (kept, not deleted).
        tx.execute(rowutil::stmt(
            "UPDATE party_addresses SET is_primary = FALSE, updated_at = NOW(), \
             row_version = row_version + 1 \
             WHERE party_id = $1::uuid AND address_kind = $2 AND is_primary \
               AND ($3::uuid IS NULL OR address_id <> $3::uuid)",
            vec![
                party_id.to_string().into(),
                input.address_kind.as_str().into(),
                input.address_id.map(|u| u.to_string()).into(),
            ],
        ))
        .await?;
    }
    if let Some(address_id) = input.address_id {
        // Edit in place: the same address keeps its id and gains a version.
        let res = tx
            .execute(rowutil::stmt(
                "UPDATE party_addresses SET address_kind = $4, line1 = $5, line2 = $6, \
                 city = $7, region = $8, postal_code = $9, country_code = $10, \
                 is_primary = $11, updated_at = NOW(), row_version = row_version + 1 \
                 WHERE address_id = $1::uuid AND party_id = $2::uuid AND entity_id = $3::uuid",
                vec![
                    address_id.to_string().into(),
                    party_id.to_string().into(),
                    inv.context.entity_id().to_string().into(),
                    input.address_kind.as_str().into(),
                    input.line1.clone().into(),
                    input.line2.clone().into(),
                    input.city.clone().into(),
                    input.region.clone().into(),
                    input.postal_code.clone().into(),
                    input.country_code.clone().into(),
                    input.is_primary.into(),
                ],
            ))
            .await?;
        if res.rows_affected() == 0 {
            return Err(MasterDataError::not_found("party_addresses", address_id));
        }
        return Ok(());
    }
    let address_id = digest::address_identity(&party_id, &input.address_key, &inv.command_id);
    // Upsert key = the deterministic identity — a repeated command key
    // names the same row; a different key is a different address.
    tx.execute(rowutil::stmt(
        "INSERT INTO party_addresses (address_id, entity_id, party_id, address_kind, line1, line2, \
         city, region, postal_code, country_code, is_primary) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5, $6, $7, $8, $9, $10, $11) \
         ON CONFLICT (address_id) DO UPDATE SET \
            address_kind = EXCLUDED.address_kind, line1 = EXCLUDED.line1, \
            line2 = EXCLUDED.line2, city = EXCLUDED.city, region = EXCLUDED.region, \
            postal_code = EXCLUDED.postal_code, country_code = EXCLUDED.country_code, \
            is_primary = EXCLUDED.is_primary, updated_at = NOW(), \
            row_version = party_addresses.row_version + 1",
        vec![
            address_id.to_string().into(),
            inv.context.entity_id().to_string().into(),
            party_id.to_string().into(),
            input.address_kind.as_str().into(),
            input.line1.clone().into(),
            input.line2.clone().into(),
            input.city.clone().into(),
            input.region.clone().into(),
            input.postal_code.clone().into(),
            input.country_code.clone().into(),
            input.is_primary.into(),
        ],
    ))
    .await?;
    Ok(())
}

async fn upsert_channel(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    party_id: Uuid,
    input: &ChannelInput,
) -> Result<(), MasterDataError> {
    if input.channel_key.trim().is_empty()
        || input.channel_value.trim().is_empty()
        || input.channel_value.len() > 255
    {
        return Err(MasterDataError::forbidden("invalid_channel_input"));
    }
    if input.is_primary {
        tx.execute(rowutil::stmt(
            "UPDATE party_contact_channels SET is_primary = FALSE, updated_at = NOW(), \
             row_version = row_version + 1 \
             WHERE party_id = $1::uuid AND channel = $2 AND is_primary \
               AND ($3::uuid IS NULL OR contact_channel_id <> $3::uuid)",
            vec![
                party_id.to_string().into(),
                input.channel.as_str().into(),
                input.channel_id.map(|u| u.to_string()).into(),
            ],
        ))
        .await?;
    }
    if let Some(channel_id) = input.channel_id {
        let res = tx
            .execute(rowutil::stmt(
                "UPDATE party_contact_channels SET channel = $4, channel_value = $5, \
                 is_primary = $6, updated_at = NOW(), row_version = row_version + 1 \
                 WHERE contact_channel_id = $1::uuid AND party_id = $2::uuid \
                   AND entity_id = $3::uuid",
                vec![
                    channel_id.to_string().into(),
                    party_id.to_string().into(),
                    inv.context.entity_id().to_string().into(),
                    input.channel.as_str().into(),
                    input.channel_value.clone().into(),
                    input.is_primary.into(),
                ],
            ))
            .await?;
        if res.rows_affected() == 0 {
            return Err(MasterDataError::not_found(
                "party_contact_channels",
                channel_id,
            ));
        }
        return Ok(());
    }
    let channel_id = digest::channel_identity(&party_id, &input.channel_key, &inv.command_id);
    tx.execute(rowutil::stmt(
        "INSERT INTO party_contact_channels (contact_channel_id, entity_id, party_id, channel, \
         channel_value, is_primary, verified) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5, $6, FALSE) \
         ON CONFLICT (contact_channel_id) DO UPDATE SET \
            channel = EXCLUDED.channel, channel_value = EXCLUDED.channel_value, \
            is_primary = EXCLUDED.is_primary, updated_at = NOW(), \
            row_version = party_contact_channels.row_version + 1",
        vec![
            channel_id.to_string().into(),
            inv.context.entity_id().to_string().into(),
            party_id.to_string().into(),
            input.channel.as_str().into(),
            input.channel_value.clone().into(),
            input.is_primary.into(),
        ],
    ))
    .await?;
    Ok(())
}

async fn upsert_tax_identity(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    party_id: Uuid,
    input: &TaxIdentityInput,
) -> Result<(), MasterDataError> {
    if input.jurisdiction.len() != 2
        || !input.jurisdiction.chars().all(|c| c.is_ascii_uppercase())
        || input.identity_type.trim().is_empty()
        || input.identity_type.len() > 31
        || input.identity_value.trim().is_empty()
        || input.identity_value.len() > 63
    {
        return Err(MasterDataError::forbidden("invalid_tax_identity_input"));
    }
    // Normalized and checked per type (requirement 2.2); an invalid value is
    // refused with a named reason and nothing is stored.
    let identity_type = validate::normalize_identity_type(&input.identity_type);
    let identity_value =
        validate::check_identity(&input.jurisdiction, &identity_type, &input.identity_value)
            .map_err(|reason| {
                MasterDataError::forbidden(format!("invalid_tax_identity:{reason}"))
            })?;
    let tax_identity_id = digest::tax_identity_id(&party_id, &input.jurisdiction, &identity_type);
    tx.execute(rowutil::stmt(
        "INSERT INTO party_tax_identities (tax_identity_id, entity_id, party_id, jurisdiction, \
         identity_type, identity_value, valid_from, valid_to) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5, $6, $7::date, $8::date) \
         ON CONFLICT (party_id, jurisdiction, identity_type) DO UPDATE SET \
            identity_value = EXCLUDED.identity_value, \
            valid_from = EXCLUDED.valid_from, valid_to = EXCLUDED.valid_to, \
            updated_at = NOW(), \
            row_version = party_tax_identities.row_version + 1",
        vec![
            tax_identity_id.to_string().into(),
            inv.context.entity_id().to_string().into(),
            party_id.to_string().into(),
            input.jurisdiction.clone().into(),
            identity_type.into(),
            identity_value.into(),
            input.valid_from.clone().into(),
            input.valid_to.clone().into(),
        ],
    ))
    .await?;
    Ok(())
}

/// Insert a party under a caller-pinned id (the contact importer's
/// deterministic identity) — same write shape as `create`'s insert but
/// honours `is_active` and reuses the role/channel upserts.
pub async fn insert_imported_party(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    party_id: Uuid,
    spec: &super::types::PartyCreateSpec,
    is_active: bool,
) -> Result<(), MasterDataError> {
    validate_party_input(
        &spec.display_name,
        spec.external_ref.as_deref(),
        &spec.roles,
    )?;
    let status = if is_active { "ACTIVE" } else { "INACTIVE" };
    tx.execute(rowutil::stmt(
        "INSERT INTO parties (party_id, entity_id, display_name, party_kind, external_ref, \
         status, notes, created_command_id, created_by_kind, created_by_id) \
         VALUES ($1::uuid, $2::uuid, $3, $4, $5, $6, $7, $8::uuid, $9, $10::uuid) \
         ON CONFLICT (party_id) DO NOTHING",
        vec![
            party_id.to_string().into(),
            inv.context.entity_id().to_string().into(),
            spec.display_name.clone().into(),
            spec.party_kind.as_str().into(),
            spec.external_ref.clone().into(),
            status.into(),
            spec.notes.clone().into(),
            inv.command_id.to_string().into(),
            inv.context.principal().kind_str().to_string().into(),
            inv.context.principal().id().to_string().into(),
        ],
    ))
    .await?;
    for role in &spec.roles {
        open_role(tx, inv, party_id, *role).await?;
    }
    for ch in &spec.channels {
        upsert_channel(tx, inv, party_id, ch).await?;
    }
    Ok(())
}

/// `commercial.party.create` — idempotent under `external_ref`: an
/// existing party with identical material is adopted (`adopted: true`);
/// a different party under the same ref is an `IDEMPOTENCY_CONFLICT`.
/// Roles are opened in the same transaction — a party is never
/// role-less.
pub async fn create(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    spec: &super::types::PartyCreateSpec,
) -> Result<(Party, bool), MasterDataError> {
    validate_party_input(
        &spec.display_name,
        spec.external_ref.as_deref(),
        &spec.roles,
    )?;
    let entity_id = inv.context.entity_id();

    if let Some(external_ref) = &spec.external_ref {
        if let Some(existing) = get_by_external_ref(tx, entity_id, external_ref).await? {
            // Adoption only when the identity's material is identical —
            // anything else is a same-ref collision.
            if existing.display_name == spec.display_name
                && existing.party_kind == spec.party_kind
                && existing.status == PartyStatus::Active
            {
                return Ok((existing, true));
            }
            return Err(MasterDataError::idempotency_conflict(
                "external_ref",
                external_ref,
            ));
        }
    }

    let party_id = digest::party_identity(&entity_id, &inv.envelope.idempotency_key);
    insert_party(tx, inv, party_id, spec).await?;

    for role in &spec.roles {
        open_role(tx, inv, party_id, *role).await?;
    }
    for addr in &spec.addresses {
        upsert_address(tx, inv, party_id, addr).await?;
    }
    for ch in &spec.channels {
        upsert_channel(tx, inv, party_id, ch).await?;
    }
    for tax in &spec.tax_identities {
        upsert_tax_identity(tx, inv, party_id, tax).await?;
    }

    let party = get(tx, party_id)
        .await?
        .ok_or_else(|| MasterDataError::dependency("party_insert_readback"))?;
    Ok((party, false))
}

/// `commercial.party.update` — patched fields + role opens/closes +
/// attribute upserts in one transaction under the party row lock;
/// `expected_version` is the optimistic-concurrency gate.
pub async fn update(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    spec: &super::types::PartyUpdateSpec,
) -> Result<Party, MasterDataError> {
    let party = get_for_update(tx, spec.party_id)
        .await?
        .ok_or_else(|| MasterDataError::not_found("parties", spec.party_id))?;
    if party.entity_id != inv.context.entity_id() {
        return Err(MasterDataError::not_found("parties", spec.party_id));
    }
    if party.row_version != spec.expected_version {
        return Err(MasterDataError::version_conflict("parties", spec.party_id));
    }
    if let Some(n) = &spec.display_name {
        if n.trim().is_empty() || n.len() > 255 {
            return Err(MasterDataError::forbidden("invalid_display_name"));
        }
    }

    require_terms(tx, inv.context.entity_id(), spec.default_payment_terms_id).await?;
    let credit = check_commercial(
        spec.credit_limit.as_deref(),
        spec.default_currency.as_deref(),
    )?;
    tx.execute(rowutil::stmt(
        "UPDATE parties SET display_name = COALESCE($3, display_name), \
         status = COALESCE($4, status), notes = COALESCE($5, notes), \
         default_payment_terms_id = COALESCE($6::uuid, default_payment_terms_id), \
         credit_limit = COALESCE($7::numeric, credit_limit), \
         default_currency = COALESCE($8, default_currency), \
         tax_treatment = COALESCE($9, tax_treatment), \
         updated_at = NOW(), row_version = row_version + 1 \
         WHERE party_id = $1::uuid AND entity_id = $2::uuid",
        vec![
            spec.party_id.to_string().into(),
            inv.context.entity_id().to_string().into(),
            spec.display_name.clone().into(),
            spec.status.map(|s| s.as_str().to_string()).into(),
            spec.notes.clone().into(),
            spec.default_payment_terms_id.map(|u| u.to_string()).into(),
            credit.into(),
            spec.default_currency.clone().into(),
            spec.tax_treatment.map(|t| t.as_str().to_string()).into(),
        ],
    ))
    .await?;

    for role in &spec.open_roles {
        open_role(tx, inv, spec.party_id, *role).await?;
    }
    for role in &spec.close_roles {
        close_role(tx, inv, spec.party_id, *role).await?;
    }
    for addr in &spec.addresses {
        upsert_address(tx, inv, spec.party_id, addr).await?;
    }
    for ch in &spec.channels {
        upsert_channel(tx, inv, spec.party_id, ch).await?;
    }
    for tax in &spec.tax_identities {
        upsert_tax_identity(tx, inv, spec.party_id, tax).await?;
    }

    get(tx, spec.party_id)
        .await?
        .ok_or_else(|| MasterDataError::dependency("party_update_readback"))
}

/// The facts the record warnings read, loaded inside the caller's transaction.
pub async fn facts(
    tx: &DatabaseTransaction,
    party_id: Uuid,
) -> Result<validate::PartyFacts, MasterDataError> {
    let treatment = tx
        .query_one(rowutil::stmt(
            "SELECT tax_treatment FROM parties WHERE party_id = $1::uuid",
            vec![party_id.to_string().into()],
        ))
        .await?
        .map(|r| rowutil::opt_str(&r, "tax_treatment"))
        .transpose()?
        .flatten();
    let identities = tx
        .query_all(rowutil::stmt(
            "SELECT jurisdiction, identity_type, identity_value FROM party_tax_identities \
             WHERE party_id = $1::uuid ORDER BY jurisdiction, identity_type",
            vec![party_id.to_string().into()],
        ))
        .await?
        .iter()
        .map(|r| {
            Ok((
                rowutil::req_str(r, "jurisdiction")?,
                rowutil::req_str(r, "identity_type")?,
                rowutil::req_str(r, "identity_value")?,
            ))
        })
        .collect::<Result<Vec<_>, MasterDataError>>()?;
    let addresses = tx
        .query_all(rowutil::stmt(
            "SELECT address_id::text, country_code, region FROM party_addresses \
             WHERE party_id = $1::uuid ORDER BY created_at, address_id",
            vec![party_id.to_string().into()],
        ))
        .await?
        .iter()
        .map(|r| {
            Ok((
                rowutil::req_str(r, "address_id")?,
                rowutil::req_str(r, "country_code")?,
                rowutil::opt_str(r, "region")?,
            ))
        })
        .collect::<Result<Vec<_>, MasterDataError>>()?;
    Ok(validate::PartyFacts {
        tax_treatment: treatment,
        identities,
        addresses,
    })
}

/// The warnings for a party as stored right now (requirements 2.3, 2.4).
pub async fn warnings_for(
    tx: &DatabaseTransaction,
    party_id: Uuid,
) -> Result<Vec<validate::Warning>, MasterDataError> {
    Ok(validate::warnings(&facts(tx, party_id).await?))
}
