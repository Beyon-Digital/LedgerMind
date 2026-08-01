//! Transaction-only repository surface for unqualified tenant tables.
//!
//! Tenant entity modules are intentionally crate-private. External callers can
//! only query those tables through functions in this module, and every such
//! function requires a [`sea_orm::DatabaseTransaction`]. This prevents a bare
//! pooled [`sea_orm::DatabaseConnection`] from satisfying the repository API.

use sea_orm::{
    DatabaseTransaction, EntityTrait, PaginatorTrait, QueryOrder, QuerySelect, prelude::Uuid,
};

use crate::{PersistenceError, entities};

/// A tenant-scoped chart-of-accounts row.
pub use entities::chart_of_account::Model as ChartOfAccount;
/// A tenant-scoped posted ledger-projection row.
pub use entities::projected_ledger_entry::Model as ProjectedLedgerEntry;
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

/// List every chart-of-accounts row visible inside a scoped tenant transaction.
///
/// Unordered, because the Legacy `resolve_account_balances` query declared no
/// `ORDER BY` and the ordering of `getAccountBalances` is therefore not part of
/// the frozen contract. Adding one here would be a behaviour change dressed as
/// a tidy-up; a caller needing a stable order must ask for one explicitly.
///
/// An empty table yields an empty vector rather than an error, which is what
/// lets `getAccountBalances` honour Requirement 6.18 without a special case.
pub async fn list_chart_of_accounts(
    transaction: &DatabaseTransaction,
) -> Result<Vec<ChartOfAccount>, PersistenceError> {
    Ok(entities::chart_of_account::Entity::find()
        .all(transaction)
        .await?)
}

/// Count every posted ledger-projection row visible in the transaction.
///
/// Counted over the whole visible table rather than over a page, because
/// `LedgerResult.totalCount` is the count of *all* matching rows and must stay
/// accurate when the requested offset is at or past the end (Requirement 6.19).
pub async fn count_projected_ledger_entries(
    transaction: &DatabaseTransaction,
) -> Result<u64, PersistenceError> {
    Ok(entities::projected_ledger_entry::Entity::find()
        .count(transaction)
        .await?)
}

/// Read one page of posted ledger-projection rows under a total order.
///
/// The order is `(posted_at, id)` ascending, and it is a *total* order rather
/// than merely a deterministic-looking one: `posted_at` alone ties whenever two
/// entries of the same journal post at the same instant, and a tie under
/// `LIMIT`/`OFFSET` is exactly the condition under which PostgreSQL is free to
/// return a row on two adjacent pages or on neither. Appending the primary key
/// removes the tie (Requirement 6.19).
///
/// `limit` and `offset` are `u64` so a negative value is unrepresentable here:
/// rejecting one is the caller's obligation, discharged *before* the transaction
/// is opened (see `finops-server`'s `validate_pagination`), and this signature is
/// what keeps that obligation from being silently skipped.
pub async fn list_projected_ledger_entries_page(
    transaction: &DatabaseTransaction,
    limit: u64,
    offset: u64,
) -> Result<Vec<ProjectedLedgerEntry>, PersistenceError> {
    Ok(entities::projected_ledger_entry::Entity::find()
        .order_by_asc(entities::projected_ledger_entry::Column::PostedAt)
        .order_by_asc(entities::projected_ledger_entry::Column::Id)
        .limit(limit)
        .offset(offset)
        .all(transaction)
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
    use std::collections::BTreeMap;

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

    fn account(id: u128, number: &str) -> ChartOfAccount {
        ChartOfAccount {
            id: Uuid::from_u128(id),
            account_number: number.into(),
            account_name: format!("Account {number}"),
            account_type: "ASSET".into(),
            current_balance: Decimal::new(1_0000, 4),
            is_active: true,
        }
    }

    fn entry(id: u128) -> ProjectedLedgerEntry {
        ProjectedLedgerEntry {
            id: Uuid::from_u128(id),
            source_event_id: Uuid::from_u128(id + 1000),
            journal_entry_id: Uuid::from_u128(id + 2000),
            account_id: Uuid::from_u128(id + 3000),
            debit_amount: Decimal::new(2_5000, 4),
            credit_amount: Decimal::new(0, 4),
            description: Some(format!("entry {id}")),
            posted_at: Utc::now().fixed_offset(),
        }
    }

    /// Requirement 6.18's precondition: the repository reports an empty table as
    /// an empty vector, leaving the resolver nothing to special-case.
    #[tokio::test]
    async fn listing_chart_of_accounts_reports_an_empty_table_as_an_empty_vector() {
        let connection = MockDatabase::new(DatabaseBackend::Postgres)
            .append_query_results(vec![Vec::<ChartOfAccount>::new()])
            .into_connection();
        let transaction = connection.begin().await.expect("transaction should begin");

        let rows = list_chart_of_accounts(&transaction)
            .await
            .expect("an empty chart of accounts is not an error");

        assert!(rows.is_empty());
        transaction.rollback().await.expect("should roll back");
    }

    #[tokio::test]
    async fn listing_chart_of_accounts_returns_every_visible_row() {
        let expected = vec![account(1, "1000"), account(2, "2000")];
        let connection = MockDatabase::new(DatabaseBackend::Postgres)
            .append_query_results(vec![expected.clone()])
            .into_connection();
        let transaction = connection.begin().await.expect("transaction should begin");

        let rows = list_chart_of_accounts(&transaction)
            .await
            .expect("transaction-scoped list should succeed");

        assert_eq!(rows, expected);
        transaction.rollback().await.expect("should roll back");
    }

    /// Requirement 6.19: the page is ordered by `(posted_at, id)` — the primary
    /// key breaking `posted_at` ties — and `LIMIT`/`OFFSET` are applied after it.
    #[tokio::test]
    async fn the_ledger_page_orders_by_posted_at_then_id_before_limiting() {
        let connection = MockDatabase::new(DatabaseBackend::Postgres)
            .append_query_results(vec![vec![entry(1)]])
            .into_connection();
        let transaction = connection.begin().await.expect("transaction should begin");

        let rows = list_projected_ledger_entries_page(&transaction, 5, 10)
            .await
            .expect("page read should succeed");
        assert_eq!(rows.len(), 1);

        transaction.rollback().await.expect("should roll back");
        let log = format!("{:?}", connection.into_transaction_log());
        let order = log
            .find("ORDER BY")
            .expect("the page query must carry an ORDER BY");
        let limit = log
            .find("LIMIT")
            .expect("the page query must carry a LIMIT");
        assert!(order < limit, "ORDER BY must precede LIMIT: {log}");
        assert!(
            log.contains(
                r#"ORDER BY \"projected_ledger_entries\".\"posted_at\" ASC, \"projected_ledger_entries\".\"id\" ASC"#
            ),
            "{log}"
        );
        assert!(log.contains("LIMIT $1"), "{log}");
        assert!(log.contains("OFFSET $2"), "{log}");
    }

    /// A zero limit must still be a `LIMIT 0` read rather than an unbounded one:
    /// `limit: 0` is a legal, non-negative request for no rows.
    #[tokio::test]
    async fn a_zero_limit_is_a_bounded_request_for_no_rows() {
        let connection = MockDatabase::new(DatabaseBackend::Postgres)
            .append_query_results(vec![Vec::<ProjectedLedgerEntry>::new()])
            .into_connection();
        let transaction = connection.begin().await.expect("transaction should begin");

        let rows = list_projected_ledger_entries_page(&transaction, 0, 0)
            .await
            .expect("a zero-row page is not an error");

        assert!(rows.is_empty());
        transaction.rollback().await.expect("should roll back");
        let log = format!("{:?}", connection.into_transaction_log());
        assert!(log.contains("LIMIT"), "a zero limit must still bind: {log}");
    }

    #[tokio::test]
    async fn counting_ledger_entries_counts_the_whole_visible_table() {
        let connection = MockDatabase::new(DatabaseBackend::Postgres)
            .append_query_results(vec![vec![count_row(7)]])
            .into_connection();
        let transaction = connection.begin().await.expect("transaction should begin");

        let total = count_projected_ledger_entries(&transaction)
            .await
            .expect("count should succeed");

        assert_eq!(total, 7);
        transaction.rollback().await.expect("should roll back");
        let log = format!("{:?}", connection.into_transaction_log());
        assert!(log.contains("COUNT"), "{log}");
        assert!(
            !log.contains("LIMIT"),
            "the count must not be limited to a page: {log}"
        );
    }

    /// Builds the single-column row SeaORM's `count` decodes.
    fn count_row(value: i64) -> BTreeMap<String, sea_orm::Value> {
        BTreeMap::from([("num_items".to_owned(), sea_orm::Value::BigInt(Some(value)))])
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
