use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.get_connection().execute_unprepared(r#"
CREATE TABLE contacts (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    kind VARCHAR(8) NOT NULL CHECK (kind IN ('CUSTOMER', 'VENDOR')),
    name VARCHAR(255) NOT NULL,
    email VARCHAR(255),
    phone VARCHAR(63),
    notes TEXT NOT NULL DEFAULT '',
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX contacts_kind_name ON contacts(kind, name, id);
CREATE TABLE commercial_documents (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    kind VARCHAR(8) NOT NULL CHECK (kind IN ('INVOICE', 'BILL')),
    contact_id UUID NOT NULL REFERENCES contacts(id),
    document_number VARCHAR(63) NOT NULL,
    status VARCHAR(16) NOT NULL CHECK (status IN ('DRAFT', 'ISSUED', 'PAID', 'VOID')) DEFAULT 'DRAFT',
    issue_date DATE NOT NULL,
    due_date DATE,
    currency VARCHAR(3) NOT NULL,
    total_amount NUMERIC(28,4) NOT NULL CHECK (total_amount >= 0),
    notes TEXT NOT NULL DEFAULT '',
    version INTEGER NOT NULL DEFAULT 0 CHECK (version >= 0),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE(kind, document_number)
);
CREATE INDEX commercial_documents_kind_contact ON commercial_documents(kind, contact_id, issue_date DESC);
"#).await?;
        Ok(())
    }
    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("DROP TABLE commercial_documents; DROP TABLE contacts;")
            .await?;
        Ok(())
    }
}
