//! P05 — `authorization_claims` + its state enum (global catalog side).
//!
//! Short-lived single-operation claims binding catalog authority to one
//! pending command (handoff §19.1, contracts/v1/authorization-claims.md).
//! Revocation linearizes on the `entity_memberships` row lock — no
//! cross-database transaction is claimed (ADR-0007). The DDL body is
//! `include_str!`'d from the adjacent `.sql` file, byte-identical to
//! `apps/core/src/finance/authorization/migrations/catalog.sql`.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(include_str!(
                "m20261002_000004_create_authorization_claims.sql"
            ))
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
DROP TABLE IF EXISTS global_catalog.authorization_claims;
DROP TYPE IF EXISTS global_catalog.authorization_claim_state;
"#,
            )
            .await?;
        Ok(())
    }
}
