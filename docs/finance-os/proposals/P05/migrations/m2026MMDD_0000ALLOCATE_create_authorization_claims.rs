//! Proposed global_catalog migration for P05 (`authorization_claims`). The
//! controller renames this file to the allocated `m<date>_000004_…` revision
//! inside `apps/core/migrations/global_catalog/src/` and registers it in
//! `lib.rs` + `docs/finance-os/migrations.json` — both controller-owned.
//!
//! The DDL body is `include_str!`'d from the adjacent `.sql` file so the
//! container tests execute byte-identical statements.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        conn.execute_unprepared(include_str!(
            "m2026MMDD_0000ALLOCATE_create_authorization_claims.sql"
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
