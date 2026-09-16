//! Fold-in revision: `tenant_documents` (the Document_Registry).
//!
//! Previously this table existed only as SQLAlchemy metadata in the vault
//! module — never versioned by Alembic. The re-baseline versions it
//! (Req 12.3) with DDL transcribed from `document_vault.py`.

use sea_orm_migration::async_trait;
use sea_orm_migration::sea_orm::DbErr;
use sea_orm_migration::sea_orm::ConnectionTrait;
use sea_orm_migration::{MigrationTrait, SchemaManager};

pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
-- tenant_documents — assumed read-only registry backing the document vault.
CREATE TABLE tenant_documents (
    document_id UUID PRIMARY KEY,
    blob_container TEXT NOT NULL,
    blob_path TEXT NOT NULL,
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
            .execute_unprepared("DROP TABLE IF EXISTS tenant_documents;")
            .await?;
        Ok(())
    }
}


impl sea_orm_migration::MigrationName for Migration {
    fn name(&self) -> &str {
        "m20260824_000103_create_tenant_documents"
    }
}
