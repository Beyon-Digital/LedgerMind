//! A01 — widen evidence `*_by_kind` columns from VARCHAR(16) to VARCHAR(24)
//! so `Principal::kind_str()` = 'SERVICE_PRINCIPAL' (17 chars) fits.
//! Required for service-principal-authored evidence: the copilot's
//! `request_approval` APPROVAL object and `agent.memory.record` notes both
//! write `objects::record` under the copilot's service principal.
//! The DDL body is `include_str!`'d from the adjacent `.sql` file —
//! fully idempotent (widening to an equal width is a no-op).
//!
//! Requested id: tenant_template `000123` (next free per
//! docs/finance-os/migrations.json at integration HEAD).
//! No `CREATE INDEX CONCURRENTLY` — every statement is safe inside the
//! transactional tenant migration applier (§18.3).

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(include_str!(
                "m2026MMDD_0000ALLOCATE_widen_evidence_principal_kind_columns.sql"
            ))
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // Widening is metadata-only and non-destructive; narrowing back would
        // reject live 'SERVICE_PRINCIPAL' rows, so down() is intentionally a
        // no-op — matching the contract that migrations never contract data.
        let _ = manager;
        Ok(())
    }
}
