//! `legal_entity_profile` — the tenant-local entity anchor (handoff §5.2).
//!
//! One row per tenant schema: immutable local entity ID, display/legal
//! details, functional currency, accounting timezone, profile versions,
//! primary book pointer, optimistic `version`, and migration state.
//!
//! Two hard rules live here:
//! - **functional currency is immutable after first posting** (§5.3 /
//!   contract): `first_posted_at` is stamped once by the posting layer via
//!   [`record_first_posting`]; [`set_functional_currency`] refuses after that.
//! - currency codes validate through [`super::values::CurrencyCode`]; a
//!   well-formed but unconfigured currency is `FEATURE_UNAVAILABLE`, a
//!   malformed one `INVALID_CURRENCY`.

use sea_orm::{ConnectionTrait, DatabaseTransaction, Statement};
use uuid::Uuid;

use super::error::ContextError;
use super::values::{
    CurrencyCode, DEFAULT_ACCOUNTING_TIMEZONE, DEFAULT_FUNCTIONAL_CURRENCY, DEFAULT_PROFILE_KIND,
    DEFAULT_PROFILE_VERSION,
};

/// The tenant-local entity profile row.
#[derive(Debug, Clone, PartialEq)]
pub struct LegalEntityProfile {
    pub entity_id: Uuid,
    pub display_name: String,
    pub legal_name: String,
    pub functional_currency: CurrencyCode,
    pub accounting_timezone: String,
    pub profile_kind: String,
    pub profile_version: String,
    pub country_pack_version: String,
    pub primary_book_id: Option<Uuid>,
    pub first_posted_at: Option<chrono::DateTime<chrono::Utc>>,
    pub migration_state: String,
    pub version: i32,
}

impl LegalEntityProfile {
    /// Whether the functional currency may still change (no postings yet).
    pub fn functional_currency_mutable(&self) -> bool {
        self.first_posted_at.is_none()
    }
}

/// Input for [`create_entity_profile`]. Provisioning supplies entity identity
/// from the catalog operation (P03); nothing here invents one silently.
#[derive(Debug, Clone)]
pub struct NewEntityProfile {
    pub entity_id: Uuid,
    pub display_name: String,
    pub legal_name: String,
    /// `None` applies the approved default ([`DEFAULT_FUNCTIONAL_CURRENCY`])
    /// — the reviewed §5.5 provisioning default, not a hidden locale guess.
    pub functional_currency: Option<CurrencyCode>,
    pub accounting_timezone: Option<String>,
    pub profile_kind: Option<String>,
    pub profile_version: Option<String>,
    pub country_pack_version: Option<String>,
    pub migration_state: Option<String>,
}

/// Insert the tenant-local entity profile. Idempotent on `entity_id`: the
/// provisioning protocol retries steps with the same IDs (§5.5), so a second
/// call returns the stored row when the request is identical.
pub async fn create_entity_profile(
    tx: &DatabaseTransaction,
    input: &NewEntityProfile,
) -> Result<LegalEntityProfile, ContextError> {
    let currency = input
        .functional_currency
        .unwrap_or(DEFAULT_FUNCTIONAL_CURRENCY);
    // Currency must resolve to a supported metadata profile — a well-formed
    // but unconfigured code is FEATURE_UNAVAILABLE, never a silent default.
    currency
        .metadata()
        .map_err(|_| ContextError::unsupported_currency(currency.as_str()))?;

    let existing = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT entity_id::text, display_name, legal_name, functional_currency, \
             accounting_timezone, profile_kind, profile_version, country_pack_version, \
             primary_book_id::text, first_posted_at, migration_state, version \
             FROM legal_entity_profile WHERE entity_id = $1::uuid",
            [input.entity_id.to_string().into()],
        ))
        .await?;
    if let Some(row) = existing {
        return row_to_profile(&row);
    }

    tx.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "INSERT INTO legal_entity_profile \
         (entity_id, display_name, legal_name, functional_currency, accounting_timezone, \
          profile_kind, profile_version, country_pack_version, migration_state) \
         VALUES ($1::uuid, $2, $3, $4, $5, $6, $7, $8, $9)",
        [
            input.entity_id.to_string().into(),
            input.display_name.clone().into(),
            input.legal_name.clone().into(),
            currency.as_str().into(),
            input
                .accounting_timezone
                .clone()
                .unwrap_or_else(|| DEFAULT_ACCOUNTING_TIMEZONE.to_string())
                .into(),
            input
                .profile_kind
                .clone()
                .unwrap_or_else(|| DEFAULT_PROFILE_KIND.to_string())
                .into(),
            input
                .profile_version
                .clone()
                .unwrap_or_else(|| DEFAULT_PROFILE_VERSION.to_string())
                .into(),
            input
                .country_pack_version
                .clone()
                .unwrap_or_default()
                .into(),
            input
                .migration_state
                .clone()
                .unwrap_or_else(|| "ACTIVE".to_string())
                .into(),
        ],
    ))
    .await?;
    get_entity_profile(tx, input.entity_id)
        .await?
        .ok_or_else(|| ContextError::not_found("legal_entity_profile", input.entity_id))
}

/// Fetch the profile — `None` when the tenant has not been provisioned.
pub async fn get_entity_profile(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
) -> Result<Option<LegalEntityProfile>, ContextError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT entity_id::text, display_name, legal_name, functional_currency, \
             accounting_timezone, profile_kind, profile_version, country_pack_version, \
             primary_book_id::text, first_posted_at, migration_state, version \
             FROM legal_entity_profile WHERE entity_id = $1::uuid",
            [entity_id.to_string().into()],
        ))
        .await?;
    row.map(|r| row_to_profile(&r)).transpose()
}

/// Change the functional currency — rejected once any posting exists
/// (`first_posted_at` set). The check and the write run inside the caller's
/// transaction against a `FOR UPDATE` profile row: a concurrent first
/// posting cannot slip between check and update.
pub async fn set_functional_currency(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    currency: CurrencyCode,
    expected_version: i32,
) -> Result<LegalEntityProfile, ContextError> {
    currency
        .metadata()
        .map_err(|_| ContextError::unsupported_currency(currency.as_str()))?;
    let row = lock_profile_for_update(tx, entity_id).await?;
    let profile = row_to_profile(&row)?;
    if profile.version != expected_version {
        return Err(ContextError::version_conflict(
            "legal_entity_profile",
            entity_id,
            expected_version as i64,
        ));
    }
    if !profile.functional_currency_mutable() {
        return Err(ContextError::currency_immutable(entity_id));
    }
    tx.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "UPDATE legal_entity_profile SET functional_currency = $2, \
         version = version + 1, updated_at = NOW() WHERE entity_id = $1::uuid",
        [entity_id.to_string().into(), currency.as_str().into()],
    ))
    .await?;
    get_entity_profile(tx, entity_id)
        .await?
        .ok_or_else(|| ContextError::not_found("legal_entity_profile", entity_id))
}

/// Stamp `first_posted_at` — called by the posting layer (P07) inside the
/// posting transaction so the currency gate engages atomically with the
/// first recorded posting. Idempotent: an existing stamp is preserved.
pub async fn record_first_posting(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
) -> Result<(), ContextError> {
    let row = lock_profile_for_update(tx, entity_id).await?;
    let stamped: Option<chrono::DateTime<chrono::Utc>> = row.try_get("", "first_posted_at")?;
    if stamped.is_some() {
        return Ok(());
    }
    tx.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "UPDATE legal_entity_profile SET first_posted_at = NOW(), \
         version = version + 1, updated_at = NOW() WHERE entity_id = $1::uuid",
        [entity_id.to_string().into()],
    ))
    .await?;
    Ok(())
}

/// Point the profile at its primary book. Called by the book service while
/// holding the profile row lock + version check inside the same transaction.
pub(crate) async fn set_primary_book(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    book_id: Uuid,
    expected_version: i32,
) -> Result<(), ContextError> {
    let row = lock_profile_for_update(tx, entity_id).await?;
    let version: i32 = row.try_get("", "version")?;
    if version != expected_version {
        return Err(ContextError::version_conflict(
            "legal_entity_profile",
            entity_id,
            expected_version as i64,
        ));
    }
    tx.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "UPDATE legal_entity_profile SET primary_book_id = $2::uuid, \
         version = version + 1, updated_at = NOW() WHERE entity_id = $1::uuid",
        [entity_id.to_string().into(), book_id.to_string().into()],
    ))
    .await?;
    Ok(())
}

/// `FOR KEY SHARE` on the profile row — the posting lane's lock when it is
/// NOT stamping `first_posted_at`. Every posting takes a profile lock at the
/// same order position (this, or the stamp's `FOR UPDATE`), so the
/// `book_journals.entity_id` FK share-check after the head advance always
/// finds the row already held by this transaction.
pub async fn lock_profile_key_share(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
) -> Result<(), ContextError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT entity_id FROM legal_entity_profile \
             WHERE entity_id = $1::uuid FOR KEY SHARE",
            [entity_id.to_string().into()],
        ))
        .await?;
    row.ok_or_else(|| ContextError::not_found("legal_entity_profile", entity_id))?;
    Ok(())
}

async fn lock_profile_for_update(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
) -> Result<sea_orm::QueryResult, ContextError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT entity_id::text, display_name, legal_name, functional_currency, \
             accounting_timezone, profile_kind, profile_version, country_pack_version, \
             primary_book_id::text, first_posted_at, migration_state, version \
             FROM legal_entity_profile WHERE entity_id = $1::uuid FOR UPDATE",
            [entity_id.to_string().into()],
        ))
        .await?;
    row.ok_or_else(|| ContextError::not_found("legal_entity_profile", entity_id))
}

fn row_to_profile(row: &sea_orm::QueryResult) -> Result<LegalEntityProfile, ContextError> {
    let entity_id: String = row.try_get("", "entity_id").map_err(ContextError::from)?;
    let functional_currency: String = row
        .try_get("", "functional_currency")
        .map_err(ContextError::from)?;
    let currency = CurrencyCode::parse(&functional_currency)
        .map_err(|_| ContextError::invalid_currency(&functional_currency))?;
    let primary_book_id: Option<String> = row
        .try_get("", "primary_book_id")
        .map_err(ContextError::from)?;
    let first_posted_at: Option<chrono::DateTime<chrono::Utc>> = row
        .try_get("", "first_posted_at")
        .map_err(ContextError::from)?;
    Ok(LegalEntityProfile {
        entity_id: Uuid::parse_str(&entity_id)
            .map_err(|_| ContextError::retryable("entity_id_decode"))?,
        display_name: row
            .try_get("", "display_name")
            .map_err(ContextError::from)?,
        legal_name: row.try_get("", "legal_name").map_err(ContextError::from)?,
        functional_currency: currency,
        accounting_timezone: row
            .try_get("", "accounting_timezone")
            .map_err(ContextError::from)?,
        profile_kind: row
            .try_get("", "profile_kind")
            .map_err(ContextError::from)?,
        profile_version: row
            .try_get("", "profile_version")
            .map_err(ContextError::from)?,
        country_pack_version: row
            .try_get("", "country_pack_version")
            .map_err(ContextError::from)?,
        primary_book_id: match primary_book_id {
            Some(id) => Some(
                Uuid::parse_str(&id)
                    .map_err(|_| ContextError::retryable("primary_book_id_decode"))?,
            ),
            None => None,
        },
        first_posted_at,
        migration_state: row
            .try_get("", "migration_state")
            .map_err(ContextError::from)?,
        version: row.try_get("", "version").map_err(ContextError::from)?,
    })
}
