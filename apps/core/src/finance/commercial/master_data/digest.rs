//! Deterministic identities for commercial master data (handoff §6.3,
//! §18.2). Every row the lane writes derives from stable inputs — the
//! entity id, a business key, or the invoking command's idempotency key —
//! never generated randomness, so a replayed command names the same rows
//! and an interrupted import re-derives byte-identical identities.
//! Derivations extend the reviewed `commands::digest` SHA-256/namespace
//! scheme.

use uuid::Uuid;

use crate::finance::commands::digest;

fn derive_uuid(namespace: &str, key: &str) -> Uuid {
    let digest = digest::sha256(format!("{namespace}\0{key}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    Uuid::from_bytes(bytes)
}

/// `parties.party_id` for an explicit create — deterministic per
/// (entity, idempotency key) so a retried command names the same row.
pub fn party_identity(entity_id: &Uuid, idempotency_key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/commercial/party/v1",
        &format!("{entity_id}:{idempotency_key}"),
    )
}

/// `parties.party_id` for a legacy-contact import — deterministic per
/// (entity, contact id) so re-running the import names the same party
/// (the `legacy_contact_map` claim dedupes before creation anyway).
pub fn imported_party_identity(entity_id: &Uuid, legacy_contact_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/commercial/party-import/v1",
        &format!("{entity_id}:{legacy_contact_id}"),
    )
}

/// `party_roles.party_role_id` — one open membership per (party, role).
pub fn role_identity(party_id: &Uuid, role: &str, command_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/commercial/party-role/v1",
        &format!("{party_id}:{role}:{command_id}"),
    )
}

/// `party_addresses.address_id` — deterministic per command + key.
pub fn address_identity(party_id: &Uuid, address_key: &str, command_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/commercial/party-address/v1",
        &format!("{party_id}:{address_key}:{command_id}"),
    )
}

/// `party_contact_channels.contact_channel_id`.
pub fn channel_identity(party_id: &Uuid, channel_key: &str, command_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/commercial/party-channel/v1",
        &format!("{party_id}:{channel_key}:{command_id}"),
    )
}

/// `party_tax_identities.tax_identity_id`.
pub fn tax_identity_id(party_id: &Uuid, jurisdiction: &str, identity_type: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/commercial/party-tax/v1",
        &format!("{party_id}:{jurisdiction}:{identity_type}"),
    )
}

/// Id of a row copied from a merged-away party onto the survivor: deterministic
/// per (survivor, kind, source row), so a replayed merge names the same rows.
pub fn merged_row_identity(target_party_id: &Uuid, kind: &str, source_row_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/commercial/party-merge-row/v1",
        &format!("{target_party_id}:{kind}:{source_row_id}"),
    )
}

/// `payment_terms.payment_terms_id` — the code is the business key.
pub fn payment_terms_identity(entity_id: &Uuid, code: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/commercial/payment-terms/v1",
        &format!("{entity_id}:{code}"),
    )
}

/// `beneficiary_details.beneficiary_id` — (party, label) is the business
/// key, so payment lanes can name a beneficiary deterministically.
pub fn beneficiary_identity(entity_id: &Uuid, party_id: &Uuid, label: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/commercial/beneficiary/v1",
        &format!("{entity_id}:{party_id}:{label}"),
    )
}

/// `beneficiary_revisions.beneficiary_revision_id` — one revision row per
/// (beneficiary, revision) — the append-only link in the chain.
pub fn revision_identity(beneficiary_id: &Uuid, revision: i64) -> Uuid {
    derive_uuid(
        "ledgermind/finance/commercial/beneficiary-revision/v1",
        &format!("{beneficiary_id}:{revision}"),
    )
}

/// `catalog_items.catalog_item_id` — the SKU is the business key.
pub fn catalog_item_identity(entity_id: &Uuid, sku: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/commercial/catalog-item/v1",
        &format!("{entity_id}:{sku}"),
    )
}

/// `catalog_item_classifications.classification_id` — one row per (item,
/// sequence), so a replay names the same row.
pub fn classification_identity(catalog_item_id: &Uuid, seq: i32) -> Uuid {
    derive_uuid(
        "ledgermind/finance/commercial/catalog-classification/v1",
        &format!("{catalog_item_id}:{seq}"),
    )
}

/// `prices.price_id` — one row per (item, list, currency, valid_from).
pub fn price_identity(
    catalog_item_id: &Uuid,
    price_list: &str,
    currency: &str,
    valid_from: &str,
) -> Uuid {
    derive_uuid(
        "ledgermind/finance/commercial/price/v1",
        &format!("{catalog_item_id}:{price_list}:{currency}:{valid_from}"),
    )
}

/// `account_role_mappings.account_role_mapping_id` — (book, role,
/// currency) is the business key; `currency` absent = the wildcard row.
pub fn account_role_identity(book_id: &Uuid, account_role: &str, currency: Option<&str>) -> Uuid {
    derive_uuid(
        "ledgermind/finance/commercial/account-role/v1",
        &format!("{book_id}:{account_role}:{}", currency.unwrap_or("*")),
    )
}

/// SHA-256 binding of a beneficiary's stored detail set — what
/// `verify_binding`-style consumers prove has not silently moved. Only
/// masked display + the opaque secret reference are digested; the raw
/// secret material never reaches this schema.
pub fn detail_hash(currency: &str, account_display: &str, secret_ref: &str) -> String {
    digest::sha256_hex(&format!(
        "ledgermind/finance/commercial/beneficiary-detail/v1\0{currency}\0{account_display}\0{secret_ref}"
    ))
}

/// WorkItem dedupe key for an invalidated payment approval — one durable
/// attention row per (approval, revision it was superseded by).
pub fn reapproval_work_item_key(approval_id: &Uuid, revision: i64) -> String {
    format!("payment-reapproval:{approval_id}:{revision}")
}

/// WorkItem dedupe key for a duplicate-party suspect cluster — one item
/// per normalized name cluster, reopened in place as members accrete.
pub fn duplicate_work_item_key(entity_id: &Uuid, normalized_name: &str) -> String {
    let h = digest::sha256_hex(normalized_name);
    format!("party-duplicate:{entity_id}:{h}")
}
