//! Transaction-only repository surface for unqualified tenant tables.
//!
//! Tenant entity modules are intentionally crate-private. External callers can
//! only query those tables through functions in this module, and every such
//! function requires a [`sea_orm::DatabaseTransaction`]. This prevents a bare
//! pooled [`sea_orm::DatabaseConnection`] from satisfying the repository API.

use sea_orm::{DatabaseTransaction, EntityTrait, prelude::Uuid};

use crate::{PersistenceError, entities};

/// A tenant-scoped chart-of-accounts row.
pub use entities::chart_of_account::Model as ChartOfAccount;
/// A tenant-scoped document row used by the vault.
pub use entities::tenant_document::Model as TenantDocument;

/// Find one chart-of-accounts row inside an already scoped tenant transaction.
pub async fn find_chart_of_account_by_id(
    transaction: &DatabaseTransaction,
    id: Uuid,
) -> Result<Option<ChartOfAccount>, PersistenceError> {
    Ok(entities::chart_of_account::Entity::find_by_id(id)
        .one(transaction)
        .await?)
}

/// Find one document row inside an already scoped tenant transaction.
pub async fn find_tenant_document_by_id(
    transaction: &DatabaseTransaction,
    id: Uuid,
) -> Result<Option<TenantDocument>, PersistenceError> {
    Ok(entities::tenant_document::Entity::find_by_id(id)
        .one(transaction)
        .await?)
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use sea_orm::{DatabaseBackend, MockDatabase, TransactionTrait, prelude::Decimal};

    use super::*;

    #[tokio::test]
    async fn chart_of_account_lookup_runs_through_a_database_transaction() {
        let id = Uuid::from_u128(1);
        let expected = ChartOfAccount {
            id,
            account_number: "1000".into(),
            account_name: "Cash".into(),
            account_type: "ASSET".into(),
            current_balance: Decimal::new(125_0000, 4),
            is_active: true,
        };
        let connection = MockDatabase::new(DatabaseBackend::Postgres)
            .append_query_results(vec![vec![expected.clone()]])
            .into_connection();
        let transaction = connection.begin().await.expect("transaction should begin");

        let actual = find_chart_of_account_by_id(&transaction, id)
            .await
            .expect("transaction-scoped lookup should succeed");

        assert_eq!(actual, Some(expected));
        transaction
            .rollback()
            .await
            .expect("test transaction should roll back");
    }

    #[tokio::test]
    async fn tenant_document_lookup_runs_through_a_database_transaction() {
        let id = Uuid::from_u128(2);
        let expected = TenantDocument {
            document_id: id,
            blob_container: "receipts".into(),
            blob_path: "2026/example.pdf".into(),
            created_at: Utc::now().fixed_offset(),
        };
        let connection = MockDatabase::new(DatabaseBackend::Postgres)
            .append_query_results(vec![vec![expected.clone()]])
            .into_connection();
        let transaction = connection.begin().await.expect("transaction should begin");

        let actual = find_tenant_document_by_id(&transaction, id)
            .await
            .expect("transaction-scoped lookup should succeed");

        assert_eq!(actual, Some(expected));
        transaction
            .rollback()
            .await
            .expect("test transaction should roll back");
    }
}
