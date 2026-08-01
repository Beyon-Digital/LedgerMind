use finops_db::tenant_repository::find_tenant_document_by_id;
use sea_orm::{DatabaseConnection, prelude::Uuid};

async fn query_with_bare_connection(connection: &DatabaseConnection, id: Uuid) {
    let _ = find_tenant_document_by_id(connection, id).await;
}

fn main() {}
