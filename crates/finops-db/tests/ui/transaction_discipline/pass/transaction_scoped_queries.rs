use finops_core::TenantContext;
use finops_db::{
    PersistenceError, Registry,
    tenant_repository::{find_chart_of_account_by_id, find_tenant_document_by_id},
    tenant_txn,
};
use sea_orm::{DatabaseConnection, prelude::Uuid};

async fn query_after_tenant_txn(
    registry: &Registry,
    catalog: &DatabaseConnection,
    context: &TenantContext,
    id: Uuid,
) -> Result<(), PersistenceError> {
    let transaction = tenant_txn(registry, catalog, context).await?;
    let _ = find_chart_of_account_by_id(&transaction, id).await?;
    let _ = find_tenant_document_by_id(&transaction, id).await?;
    transaction.rollback().await?;
    Ok(())
}

fn main() {}
