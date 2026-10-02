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
pub async fn seed_tenant_context(
    tx: &DatabaseTransaction,
    profile: &EntityProfileSeed<'_>,
    preferences: &Preferences,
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
    let mut accounts = vec![
        ("1000", "Cash", "ASSET"),
        ("1100", "Accounts receivable", "ASSET"),
        ("1200", "Bank", "ASSET"),
        ("1400", "Recoverable tax", "ASSET"),
        ("2000", "Accounts payable", "LIABILITY"),
        ("2100", "Tax payable", "LIABILITY"),
        ("3000", "Owner equity", "EQUITY"),
        ("4000", "Sales revenue", "REVENUE"),
        ("6000", "Operating expenses", "EXPENSE"),
    ];
    if preferences.business_type == "retail" {
        accounts.extend([
            ("1300", "Inventory", "ASSET"),
            ("5000", "Cost of goods sold", "EXPENSE"),
            ("6100", "Inventory adjustment", "EXPENSE"),
        ]);
    }
    for (number, name, kind) in accounts {
        tx.execute(sql("INSERT INTO chart_of_accounts (id,account_number,account_name,account_type,current_balance) VALUES ($1,$2,$3,$4,0.0000) ON CONFLICT (account_number) DO NOTHING", vec![Uuid::new_v4().into(), number.into(), name.into(), kind.into()])).await?;
    }
    Ok(())
}
