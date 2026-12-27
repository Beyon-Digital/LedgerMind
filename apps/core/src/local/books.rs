//! The local workspace's books.
//!
//! The local tenant is created by the database bootstrap, not by company
//! provisioning, so this does on every start what provisioning does once: the
//! entity profile, starter chart, primary book and fiscal calendar, then the
//! numbering series and posting accounts.

use sea_orm::{ConnectionTrait, DatabaseTransaction, TransactionTrait};
use uuid::Uuid;

use crate::db::DbRegistry;
use crate::finance::clock::zone_of_country;
use crate::finance::identity::seed::{self, EntityProfileSeed};
use crate::finance::identity::types::IdentityError;
use crate::finance::identity::{ddl, defaults, ids, map_existing_tenant};
use crate::workspaces::{sql, Preferences};

/// What the person chose when they made this workspace, handed over by the
/// desktop shell. Read only while the books are not open yet.
const NAME_ENV: &str = "LEDGERMIND_WORKSPACE_NAME";
const COUNTRY_ENV: &str = "LEDGERMIND_WORKSPACE_COUNTRY";
const CURRENCY_ENV: &str = "LEDGERMIND_WORKSPACE_CURRENCY";
const YEAR_START_ENV: &str = "LEDGERMIND_WORKSPACE_YEAR_START";

/// The setup chosen for new books, if a complete and valid one was given.
fn chosen(get: impl Fn(&str) -> Option<String>) -> Option<Preferences> {
    let value = |name: &str| get(name).map(|v| v.trim().to_string());
    let preferences = Preferences {
        country: value(COUNTRY_ENV)?,
        base_currency: value(CURRENCY_ENV)?,
        fiscal_year_start_month: value(YEAR_START_ENV)?.parse().ok()?,
        business_type: "service".to_string(),
    };
    match preferences.validate() {
        Ok(()) => Some(preferences),
        Err(error) => {
            tracing::warn!(?error, "the workspace setup given at start is not usable");
            None
        }
    }
}

/// The business's name, which the books carry onto documents.
fn chosen_name(get: impl Fn(&str) -> Option<String>) -> Option<String> {
    get(NAME_ENV)
        .map(|name| name.trim().chars().take(80).collect::<String>())
        .filter(|name| !name.is_empty())
}

/// Open the books if they are not open and return the legal entity's id.
pub async fn open(registry: &DbRegistry, tenant_id: Uuid) -> Result<Uuid, IdentityError> {
    let tenant = registry
        .catalog
        .query_one(sql(
            "SELECT name, target_schema_name FROM global_catalog.tenants WHERE id=$1",
            vec![tenant_id.into()],
        ))
        .await?
        .ok_or_else(|| IdentityError::dependency("local tenant row missing"))?;
    let name: String = tenant.try_get("", "name")?;
    let schema: String = tenant.try_get("", "target_schema_name")?;
    let safe = crate::identifiers::assert_safe_schema_name(&schema)
        .map_err(|_| IdentityError::dependency("local schema name rejected"))?;
    let conn = registry.dedicated_tenant_pool_connection().await?;
    let tx = conn.begin().await?;
    tx.execute_unprepared(&format!("SET LOCAL search_path TO \"{safe}\", public"))
        .await?;
    tx.execute_unprepared(ddl::TENANT_DDL).await?;
    // The bootstrap seed schema carries no `workspace_preferences` row. With no
    // setup given (a runtime started by hand) the workspace is Indian, whose
    // financial year starts in April.
    let chosen = chosen(|name| std::env::var(name).ok());
    let first = chosen.clone().unwrap_or_else(|| Preferences {
        base_currency: "INR".to_string(),
        country: "IN".to_string(),
        fiscal_year_start_month: 4,
        business_type: "service".to_string(),
    });
    tx.execute(sql(
        "INSERT INTO workspace_preferences \
         (base_currency,country,fiscal_year_start_month,business_type) \
         VALUES ($1,$2,$3,$4) ON CONFLICT (singleton) DO NOTHING",
        vec![
            first.base_currency.into(),
            first.country.into(),
            first.fiscal_year_start_month.into(),
            first.business_type.into(),
        ],
    ))
    .await?;
    let needs_books = needs_books(&tx, tenant_id).await?;
    if needs_books && chosen.is_none() {
        // Earlier versions wrote January without asking. No books depend on it
        // yet; a year the person saved in Settings (version above 0) stays.
        tx.execute_unprepared(
            "UPDATE workspace_preferences SET fiscal_year_start_month = 4 \
             WHERE country = 'IN' AND fiscal_year_start_month = 1 AND version = 0",
        )
        .await?;
    }
    // The catalog's own row keeps its name: the next start finds the tenant by it.
    let business = chosen_name(|name| std::env::var(name).ok()).filter(|_| needs_books);
    if needs_books {
        seed_books(&tx, tenant_id, business.as_deref().unwrap_or(&name)).await?;
    }
    tx.commit().await?;

    let mapped = map_existing_tenant(registry, tenant_id).await?;
    if let Some(business) = business {
        registry
            .catalog
            .execute(sql(
                "UPDATE global_catalog.legal_entity_directory \
                 SET display_name = $2, updated_at = NOW() WHERE entity_id = $1",
                vec![mapped.entity_id.into(), business.into()],
            ))
            .await?;
    }
    // Best effort, as for every workspace: the next start tries again.
    if let Err(error) = defaults::apply(registry, tenant_id).await {
        tracing::warn!(%error, "local workspace defaults were not applied");
    }
    Ok(mapped.entity_id)
}

/// A new install has no profile. Earlier versions mapped it as a legacy tenant
/// and stopped there; such an install gets its books too, unless something was
/// posted the legacy way, which only the migration pipeline may carry over.
async fn needs_books(tx: &DatabaseTransaction, tenant_id: Uuid) -> Result<bool, IdentityError> {
    let Some(row) = tx
        .query_one(sql(
            "SELECT migration_state, \
               EXISTS (SELECT 1 FROM books WHERE entity_id = $1) AS has_book, \
               EXISTS (SELECT 1 FROM projected_ledger_entries) AS has_postings \
             FROM legal_entity_profile WHERE entity_id = $1",
            vec![ids::legacy_entity_id(tenant_id).into()],
        ))
        .await?
    else {
        return Ok(true);
    };
    let state: String = row.try_get("", "migration_state")?;
    if state != "MAPPED" || row.try_get::<bool>("", "has_book")? {
        return Ok(false);
    }
    if row.try_get::<bool>("", "has_postings")? {
        tracing::warn!("local workspace has legacy postings and no book: not opening one");
        return Ok(false);
    }
    Ok(true)
}

async fn seed_books(
    tx: &DatabaseTransaction,
    tenant_id: Uuid,
    name: &str,
) -> Result<(), IdentityError> {
    let row = tx
        .query_one(sql(
            "SELECT base_currency, country, fiscal_year_start_month, business_type \
             FROM workspace_preferences WHERE singleton = TRUE",
            vec![],
        ))
        .await?
        .ok_or_else(|| IdentityError::dependency("local preferences missing"))?;
    let preferences = Preferences {
        base_currency: row.try_get("", "base_currency")?,
        country: row.try_get("", "country")?,
        fiscal_year_start_month: row.try_get("", "fiscal_year_start_month")?,
        business_type: row.try_get("", "business_type")?,
    };
    let entity_id = ids::legacy_entity_id(tenant_id);
    let profile = EntityProfileSeed {
        entity_id,
        organization_id: ids::legacy_organization_id(tenant_id),
        display_name: name,
        accounting_timezone: zone_of_country(&preferences.country),
        migration_state: "SEEDED",
    };
    // An install mapped earlier already has a profile row the seed keeps. It has
    // no books yet, so it takes the zone new books get.
    tx.execute(sql(
        "UPDATE legal_entity_profile SET migration_state = 'SEEDED', accounting_timezone = $2 \
         WHERE entity_id = $1 AND migration_state = 'MAPPED'",
        vec![entity_id.into(), profile.accounting_timezone.into()],
    ))
    .await?;
    seed::seed_tenant_context(tx, &profile, &preferences, tenant_id, chrono::Utc::now()).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn given(country: &str, currency: &str, month: &str) -> Option<Preferences> {
        chosen(|name: &str| match name {
            COUNTRY_ENV => Some(country.to_string()),
            CURRENCY_ENV => Some(currency.to_string()),
            YEAR_START_ENV => Some(month.to_string()),
            _ => None,
        })
    }

    #[test]
    fn a_complete_setup_is_used_as_given() {
        let preferences = given("AU", "AUD", "7").unwrap();
        assert_eq!(preferences.country, "AU");
        assert_eq!(preferences.base_currency, "AUD");
        assert_eq!(preferences.fiscal_year_start_month, 7);
        // January in India is a choice too, when somebody makes it.
        assert_eq!(given("IN", "INR", "1").unwrap().fiscal_year_start_month, 1);
    }

    #[test]
    fn the_books_take_the_business_name_when_there_is_one() {
        let named = |name: &str| {
            let name = name.to_string();
            chosen_name(move |key| (key == NAME_ENV).then(|| name.clone()))
        };
        assert_eq!(named(" Corner shop ").as_deref(), Some("Corner shop"));
        assert_eq!(named("  "), None);
        assert_eq!(named(&"x".repeat(90)).unwrap().len(), 80);
        assert_eq!(chosen_name(|_| None), None);
    }

    #[test]
    fn a_partial_or_odd_setup_is_no_setup() {
        assert!(chosen(|_| None).is_none());
        for (country, currency, month) in [
            ("au", "AUD", "7"),
            ("AU", "XXX", "7"),
            ("AU", "AUD", "13"),
            ("AU", "AUD", ""),
        ] {
            assert!(
                given(country, currency, month).is_none(),
                "{country} {currency} {month}"
            );
        }
    }
}
