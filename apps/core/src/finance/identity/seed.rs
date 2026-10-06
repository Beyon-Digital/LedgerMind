//! Tenant-local context seed — the CONTEXT_SEEDED step of the provisioning
//! protocol. Runs inside the tenant's own schema via `with_tenant_connection`
//! (tenant pool transaction only; never commits catalog state).
//!
//! `workspace_preferences` + the chart seeds mirror `workspaces::seed_tenant`
//! so a company provisioned through the directory is indistinguishable to the
//! existing tenant-scoped API surface. `legal_entity_profile` (§5.2) is the
//! new row: the tenant's own identity context.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use crate::workspaces::{sql, Preferences};

use super::types::IdentityError;

pub struct EntityProfileSeed<'a> {
    pub entity_id: Uuid,
    pub organization_id: Uuid,
    pub display_name: &'a str,
    pub accounting_timezone: &'a str,
    /// 'SEEDED' for new companies; 'MAPPED' when backfilling a legacy tenant.
    pub migration_state: &'a str,
}

/// Idempotent: every statement tolerates a prior partial run (ON CONFLICT /
/// IF NOT EXISTS), which is what makes a failed operation replayable.
/// `tenant_id` is the catalog tenant whose account streams the chart seeds
/// join — kept separate from `entity_id` since the binding is 1:1 but the
/// identities are distinct columns.
pub async fn seed_tenant_context(
    tx: &DatabaseTransaction,
    profile: &EntityProfileSeed<'_>,
    preferences: &Preferences,
    tenant_id: Uuid,
) -> Result<(), IdentityError> {
    tx.execute(sql(
        "INSERT INTO legal_entity_profile \
         (entity_id,organization_id,display_name,legal_name,functional_currency,accounting_timezone,migration_state) \
         VALUES ($1,$2,$3,$3,$4,$5,$6) ON CONFLICT (entity_id) DO NOTHING",
        vec![
            profile.entity_id.into(),
            profile.organization_id.into(),
            profile.display_name.into(),
            preferences.base_currency.clone().into(),
            profile.accounting_timezone.into(),
            profile.migration_state.into(),
        ],
    ))
    .await?;
    tx.execute(sql("INSERT INTO workspace_preferences (base_currency,country,fiscal_year_start_month,business_type) VALUES ($1,$2,$3,$4) ON CONFLICT (singleton) DO NOTHING", vec![preferences.base_currency.clone().into(), preferences.country.clone().into(), preferences.fiscal_year_start_month.into(), preferences.business_type.clone().into()])).await?;
    // Seed the starter chart as direct `chart_of_accounts` inserts — the
    // deterministic account identity is unchanged, and a re-provision is
    // idempotent on `account_number` (canonical `core.accounts.upsert`
    // owns every subsequent account write).
    crate::accounting::seed_starter_chart(tx, &tenant_id.to_string(), &preferences.business_type)
        .await?;
    Ok(())
}
