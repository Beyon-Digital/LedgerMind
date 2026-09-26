use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
ALTER TABLE global_catalog.tenants ADD COLUMN status TEXT NOT NULL DEFAULT 'ACTIVE'
    CHECK (status IN ('PROVISIONING', 'FAILED', 'ACTIVE'));
ALTER TABLE global_catalog.tenants ADD COLUMN provisioning_key UUID UNIQUE;
ALTER TABLE global_catalog.tenants ADD COLUMN provisioning_owner UUID;
ALTER TABLE global_catalog.tenants ADD COLUMN provisioning_payload JSONB;
ALTER TABLE global_catalog.tenants ADD COLUMN failure_code TEXT;
CREATE INDEX idx_tenants_active ON global_catalog.tenants(status);
CREATE UNIQUE INDEX idx_tenants_provisioning_owner ON global_catalog.tenants(provisioning_owner)
    WHERE provisioning_owner IS NOT NULL;
CREATE TABLE global_catalog.external_identity_profiles (
    user_id UUID PRIMARY KEY REFERENCES global_catalog.users(id),
    issuer TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE TABLE global_catalog.workspace_invitations (
    id UUID PRIMARY KEY,
    tenant_id UUID NOT NULL REFERENCES global_catalog.tenants(id),
    token_hash VARCHAR(64) UNIQUE NOT NULL,
    intended_identity UUID NOT NULL,
    assigned_role global_catalog.user_role NOT NULL,
    granted_scopes TEXT[] NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL,
    accepted_identity UUID REFERENCES global_catalog.users(id),
    accepted_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
"#,
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
DROP TABLE global_catalog.workspace_invitations;
DROP TABLE global_catalog.external_identity_profiles;
DROP INDEX global_catalog.idx_tenants_provisioning_owner;
DROP INDEX global_catalog.idx_tenants_active;
ALTER TABLE global_catalog.tenants DROP COLUMN failure_code, DROP COLUMN provisioning_payload,
    DROP COLUMN provisioning_owner, DROP COLUMN provisioning_key, DROP COLUMN status;
"#,
            )
            .await?;
        Ok(())
    }
}
