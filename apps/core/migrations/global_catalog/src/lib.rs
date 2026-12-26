//! Global Catalog migrator — the single ordered migration set (Req 12.1).

pub use sea_orm_migration::prelude::*;

mod m20260824_000001_create_global_catalog;
mod m20260921_000002_workspaces;
mod m20261002_000003_identity_directory;
mod m20261002_000004_create_authorization_claims;
mod m20261114_000005_admin_platform;
mod m20261114_000006_platform_admins;
mod m20261114_000007_revoked_access_tokens;
mod m20261114_000008_ai_provider_v2;
mod m20261118_000009_workspace_invite_links;
mod m20261123_000010_ai_provider_anthropic_wire;
mod m20261123_000011_ai_provider_limits;
mod m20261202_000012_ai_credits;
mod m20261219_000013_billing_interface;
mod m20261220_000014_credit_reversals;
mod m20261221_000015_platform_settings;
mod m20261225_000016_accounting_firms;
mod m20261226_000017_ai_models;
mod m20261226_000018_ai_model_prices;
mod m20261226_000019_ai_ledger_model_price;
mod m20261225_000020_operator_roles;
mod m20261225_000021_admin_credit_keys;
mod m20261225_000022_account_sessions;
mod m20261225_000023_firm_credit_pools;
mod m20261225_000024_plan_entitlements;
mod m20261225_000027_firm_client_summary_lane;
mod m20261225_000029_firm_templates;
mod m20261225_000033_ai_record_keys;
mod m20261225_000034_relay_call_records;
mod m20261225_000035_moderation;
mod m20261225_000036_ai_blocks;
mod m20261225_000038_workspace_access;
mod m20261225_000039_workspace_access_log;
mod m20261225_000045_firm_handover;

use m20260824_000001_create_global_catalog::Migration as M20260824_000001;

pub struct Migrator;

#[async_trait::async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(M20260824_000001),
            Box::new(m20260921_000002_workspaces::Migration),
            Box::new(m20261002_000003_identity_directory::Migration),
            Box::new(m20261002_000004_create_authorization_claims::Migration),
            Box::new(m20261114_000005_admin_platform::Migration),
            Box::new(m20261114_000006_platform_admins::Migration),
            Box::new(m20261114_000007_revoked_access_tokens::Migration),
            Box::new(m20261114_000008_ai_provider_v2::Migration),
            Box::new(m20261118_000009_workspace_invite_links::Migration),
            Box::new(m20261123_000010_ai_provider_anthropic_wire::Migration),
            Box::new(m20261123_000011_ai_provider_limits::Migration),
            Box::new(m20261202_000012_ai_credits::Migration),
            Box::new(m20261219_000013_billing_interface::Migration),
            Box::new(m20261220_000014_credit_reversals::Migration),
            Box::new(m20261221_000015_platform_settings::Migration),
            Box::new(m20261225_000016_accounting_firms::Migration),
            Box::new(m20261226_000017_ai_models::Migration),
            Box::new(m20261226_000018_ai_model_prices::Migration),
            Box::new(m20261226_000019_ai_ledger_model_price::Migration),
            Box::new(m20261225_000020_operator_roles::Migration),
            Box::new(m20261225_000021_admin_credit_keys::Migration),
            Box::new(m20261225_000022_account_sessions::Migration),
            Box::new(m20261225_000023_firm_credit_pools::Migration),
            Box::new(m20261225_000024_plan_entitlements::Migration),
            Box::new(m20261225_000027_firm_client_summary_lane::Migration),
            Box::new(m20261225_000029_firm_templates::Migration),
            Box::new(m20261225_000033_ai_record_keys::Migration),
            Box::new(m20261225_000034_relay_call_records::Migration),
            Box::new(m20261225_000035_moderation::Migration),
            Box::new(m20261225_000036_ai_blocks::Migration),
            Box::new(m20261225_000038_workspace_access::Migration),
            Box::new(m20261225_000039_workspace_access_log::Migration),
            Box::new(m20261225_000045_firm_handover::Migration),
        ]
    }
}
